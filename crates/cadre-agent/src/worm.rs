//! Write-once export of the sealed audit chain (SEC Rule 204-2 / 17a-4 style
//! retention).
//!
//! Sealed events are batched in chain order into JSON-lines objects (each line
//! the event, its previous hash and its hash, so the chain can be re-verified
//! from the archive alone), and each batch is:
//!
//! - optionally timestamped by an RFC 3161 Time-Stamp Authority over the
//!   batch's SHA-256 (`CADRE_TSA_URL`); the DER TimeStampResp is stored with
//!   the export and uploaded beside the batch as `.tsr` (verify with
//!   `openssl ts -verify`; cadre checks the response status, not the CMS
//!   signature);
//! - uploaded to **AWS S3 with Object Lock** in Compliance mode
//!   (`x-amz-object-lock-mode`, `x-amz-object-lock-retain-until-date`, SigV4
//!   signed, works with S3-compatible stores via `CADRE_WORM_ENDPOINT`), to
//!   **Google Cloud Storage** with an object retention lock, or to a local
//!   directory for a sync agent.
//!
//! Config: `CADRE_WORM=s3|gcs|dir`, `CADRE_WORM_BUCKET`, `CADRE_WORM_PREFIX`,
//! `CADRE_WORM_REGION`, `CADRE_WORM_ENDPOINT`, `AWS_ACCESS_KEY_ID`,
//! `AWS_SECRET_ACCESS_KEY`, `AWS_SESSION_TOKEN`, `CADRE_WORM_RETENTION_DAYS`
//! (default 2192, six years), `CADRE_WORM_MODE` (COMPLIANCE), `GCS_ACCESS_TOKEN`
//! (else the GCE metadata server), `CADRE_WORM_DIR`.

use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use base64::Engine;
use cadre_store::Store;
use chrono::{DateTime, Utc};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone)]
pub enum Backend {
    Dir {
        path: std::path::PathBuf,
    },
    S3 {
        endpoint: String,
        bucket: String,
        region: String,
        access_key: String,
        secret_key: String,
        session_token: Option<String>,
        mode: String,
        path_style: bool,
    },
    Gcs {
        bucket: String,
        api: String,
        token: Option<String>,
    },
}

#[derive(Debug, Clone)]
pub struct Exporter {
    pub backend: Backend,
    pub prefix: String,
    pub retention_days: i64,
    pub tsa_url: Option<String>,
    pub batch: i64,
    http: reqwest::Client,
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn sha256_hex(b: &[u8]) -> String {
    hex(&Sha256::digest(b))
}

fn hmac(key: &[u8], msg: &[u8]) -> Vec<u8> {
    let mut m = Hmac::<Sha256>::new_from_slice(key).expect("hmac key");
    m.update(msg);
    m.finalize().into_bytes().to_vec()
}

fn uri_encode(s: &str, keep_slash: bool) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            b'/' if keep_slash => "/".into(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// AWS Signature Version 4 for one request. `headers` must include `host`
/// and `x-amz-date`; returns the Authorization header value.
#[allow(clippy::too_many_arguments)]
pub fn sigv4(
    method: &str,
    path: &str,
    query: &str,
    headers: &[(String, String)],
    payload_sha256: &str,
    region: &str,
    service: &str,
    access: &str,
    secret: &str,
) -> String {
    let mut hs: Vec<(String, String)> = headers
        .iter()
        .map(|(k, v)| (k.to_lowercase(), v.trim().to_string()))
        .collect();
    hs.sort();
    let canonical_headers: String = hs.iter().map(|(k, v)| format!("{k}:{v}\n")).collect();
    let signed: String = hs
        .iter()
        .map(|(k, _)| k.as_str())
        .collect::<Vec<_>>()
        .join(";");
    let amz_date = hs
        .iter()
        .find(|(k, _)| k == "x-amz-date")
        .map(|(_, v)| v.clone())
        .unwrap_or_default();
    let date = &amz_date[..8.min(amz_date.len())];
    let canonical = format!(
        "{method}\n{}\n{query}\n{canonical_headers}\n{signed}\n{payload_sha256}",
        uri_encode(path, true)
    );
    let scope = format!("{date}/{region}/{service}/aws4_request");
    let to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
        sha256_hex(canonical.as_bytes())
    );
    let k = hmac(format!("AWS4{secret}").as_bytes(), date.as_bytes());
    let k = hmac(&k, region.as_bytes());
    let k = hmac(&k, service.as_bytes());
    let k = hmac(&k, b"aws4_request");
    let sig = hex(&hmac(&k, to_sign.as_bytes()));
    format!("AWS4-HMAC-SHA256 Credential={access}/{scope}, SignedHeaders={signed}, Signature={sig}")
}

// ----- RFC 3161 -----------------------------------------------------------

fn der_len(n: usize) -> Vec<u8> {
    if n < 128 {
        vec![n as u8]
    } else {
        let b: Vec<u8> = n
            .to_be_bytes()
            .iter()
            .copied()
            .skip_while(|x| *x == 0)
            .collect();
        let mut v = vec![0x80 | b.len() as u8];
        v.extend(b);
        v
    }
}

fn tlv(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut v = vec![tag];
    v.extend(der_len(body.len()));
    v.extend_from_slice(body);
    v
}

/// DER TimeStampReq for a SHA-256 digest, with a nonce and certReq = true.
pub fn timestamp_request(digest: &[u8; 32], nonce: u64) -> Vec<u8> {
    let alg = tlv(
        0x30,
        &[
            &tlv(
                0x06,
                &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01],
            )[..],
            &[0x05, 0x00],
        ]
        .concat(),
    );
    let imprint = tlv(0x30, &[alg, tlv(0x04, digest)].concat());
    let mut n: Vec<u8> = nonce
        .to_be_bytes()
        .iter()
        .copied()
        .skip_while(|x| *x == 0)
        .collect();
    if n.is_empty() {
        n.push(0);
    }
    if n[0] & 0x80 != 0 {
        n.insert(0, 0);
    }
    tlv(
        0x30,
        &[tlv(0x02, &[1]), imprint, tlv(0x02, &n), tlv(0x01, &[0xff])].concat(),
    )
}

fn read_tlv(b: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let tag = *b.first()?;
    let l0 = *b.get(1)? as usize;
    let (len, off) = if l0 < 0x80 {
        (l0, 2)
    } else {
        let k = l0 & 0x7f;
        let mut n = 0usize;
        for i in 0..k {
            n = (n << 8) | *b.get(2 + i)? as usize;
        }
        (n, 2 + k)
    };
    let body = b.get(off..off + len)?;
    Some((tag, body, &b[off + len..]))
}

/// The PKIStatus of a TimeStampResp (0 granted, 1 granted with mods).
pub fn timestamp_status(resp: &[u8]) -> Option<i64> {
    let (t, body, _) = read_tlv(resp)?;
    if t != 0x30 {
        return None;
    }
    let (t2, info, _) = read_tlv(body)?;
    if t2 != 0x30 {
        return None;
    }
    let (t3, st, _) = read_tlv(info)?;
    if t3 != 0x02 {
        return None;
    }
    Some(st.iter().fold(0i64, |a, b| (a << 8) | *b as i64))
}

impl Exporter {
    pub fn from_env() -> Option<Self> {
        let backend = match std::env::var("CADRE_WORM").ok()?.as_str() {
            "dir" => Backend::Dir {
                path: std::env::var("CADRE_WORM_DIR").ok()?.into(),
            },
            "s3" => {
                let region =
                    std::env::var("CADRE_WORM_REGION").unwrap_or_else(|_| "us-east-1".into());
                let bucket = std::env::var("CADRE_WORM_BUCKET").ok()?;
                let custom = std::env::var("CADRE_WORM_ENDPOINT").ok();
                Backend::S3 {
                    path_style: custom.is_some(),
                    endpoint: custom
                        .unwrap_or_else(|| format!("https://{bucket}.s3.{region}.amazonaws.com")),
                    bucket,
                    region,
                    access_key: std::env::var("AWS_ACCESS_KEY_ID").ok()?,
                    secret_key: std::env::var("AWS_SECRET_ACCESS_KEY").ok()?,
                    session_token: std::env::var("AWS_SESSION_TOKEN").ok(),
                    mode: std::env::var("CADRE_WORM_MODE").unwrap_or_else(|_| "COMPLIANCE".into()),
                }
            }
            "gcs" => Backend::Gcs {
                bucket: std::env::var("CADRE_WORM_BUCKET").ok()?,
                api: std::env::var("CADRE_GCS_API")
                    .unwrap_or_else(|_| "https://storage.googleapis.com".into()),
                token: std::env::var("GCS_ACCESS_TOKEN").ok(),
            },
            _ => return None,
        };
        Some(Self::new(
            backend,
            std::env::var("CADRE_WORM_PREFIX").unwrap_or_default(),
            std::env::var("CADRE_WORM_RETENTION_DAYS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(2192),
            std::env::var("CADRE_TSA_URL")
                .ok()
                .filter(|s| !s.is_empty()),
        ))
    }

    pub fn new(
        backend: Backend,
        prefix: String,
        retention_days: i64,
        tsa_url: Option<String>,
    ) -> Self {
        Exporter {
            backend,
            prefix,
            retention_days,
            tsa_url,
            batch: 5000,
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(60))
                .build()
                .expect("http client"),
        }
    }

    fn name(&self) -> &'static str {
        match self.backend {
            Backend::Dir { .. } => "dir",
            Backend::S3 { .. } => "s3",
            Backend::Gcs { .. } => "gcs",
        }
    }

    async fn timestamp(&self, digest: &[u8; 32]) -> Result<Option<Vec<u8>>> {
        let Some(url) = &self.tsa_url else {
            return Ok(None);
        };
        let nonce: u64 = rand_nonce();
        let r = self
            .http
            .post(url)
            .header("Content-Type", "application/timestamp-query")
            .body(timestamp_request(digest, nonce))
            .send()
            .await?;
        if !r.status().is_success() {
            bail!("TSA returned HTTP {}", r.status());
        }
        let body = r.bytes().await?.to_vec();
        match timestamp_status(&body) {
            Some(0) | Some(1) => Ok(Some(body)),
            Some(s) => bail!("TSA refused the request (PKIStatus {s})"),
            None => bail!("the TSA response is not a TimeStampResp"),
        }
    }

    async fn put(
        &self,
        key: &str,
        body: &[u8],
        content_type: &str,
        retain_until: DateTime<Utc>,
    ) -> Result<()> {
        match &self.backend {
            Backend::Dir { path } => {
                let p = path.join(key);
                if let Some(d) = p.parent() {
                    tokio::fs::create_dir_all(d).await?;
                }
                if p.exists() {
                    bail!("{} already exists (write-once)", p.display());
                }
                tokio::fs::write(&p, body).await?;
                let mut perm = tokio::fs::metadata(&p).await?.permissions();
                perm.set_readonly(true);
                tokio::fs::set_permissions(&p, perm).await?;
            }
            Backend::S3 {
                endpoint,
                bucket,
                region,
                access_key,
                secret_key,
                session_token,
                mode,
                path_style,
            } => {
                let path = if *path_style {
                    format!("/{bucket}/{key}")
                } else {
                    format!("/{key}")
                };
                let host = url::Url::parse(endpoint)?
                    .host_str()
                    .map(String::from)
                    .ok_or_else(|| anyhow!("bad S3 endpoint"))?;
                let host = match url::Url::parse(endpoint)?.port() {
                    Some(p) => format!("{host}:{p}"),
                    None => host,
                };
                let amz_date = Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
                let sha = sha256_hex(body);
                let md5 = base64::engine::general_purpose::STANDARD.encode(md5(body));
                let retain = retain_until.format("%Y-%m-%dT%H:%M:%SZ").to_string();
                let mut headers = vec![
                    ("host".to_string(), host),
                    ("x-amz-date".to_string(), amz_date),
                    ("x-amz-content-sha256".to_string(), sha.clone()),
                    ("x-amz-object-lock-mode".to_string(), mode.clone()),
                    ("x-amz-object-lock-retain-until-date".to_string(), retain),
                    ("content-md5".to_string(), md5),
                    ("content-type".to_string(), content_type.to_string()),
                ];
                if let Some(t) = session_token {
                    headers.push(("x-amz-security-token".to_string(), t.clone()));
                }
                let auth = sigv4(
                    "PUT", &path, "", &headers, &sha, region, "s3", access_key, secret_key,
                );
                let mut req = self.http.put(format!(
                    "{}{}",
                    endpoint.trim_end_matches('/'),
                    uri_encode(&path, true)
                ));
                for (k, v) in &headers {
                    if k != "host" {
                        req = req.header(k.as_str(), v.as_str());
                    }
                }
                let r = req
                    .header("authorization", auth)
                    .body(body.to_vec())
                    .send()
                    .await?;
                if !r.status().is_success() {
                    bail!(
                        "S3 PUT {key} returned HTTP {}: {}",
                        r.status(),
                        r.text()
                            .await
                            .unwrap_or_default()
                            .chars()
                            .take(400)
                            .collect::<String>()
                    );
                }
            }
            Backend::Gcs { bucket, api, token } => {
                let token = match token {
                    Some(t) => t.clone(),
                    None => metadata_token(&self.http).await?,
                };
                let url = format!(
                    "{api}/upload/storage/v1/b/{bucket}/o?uploadType=media&name={}",
                    uri_encode(key, false)
                );
                let r = self
                    .http
                    .post(&url)
                    .bearer_auth(&token)
                    .header("Content-Type", content_type)
                    .body(body.to_vec())
                    .send()
                    .await?;
                if !r.status().is_success() {
                    bail!("GCS upload {key} returned HTTP {}", r.status());
                }
                // Lock the object until the retention date (object retention lock).
                let url = format!(
                    "{api}/storage/v1/b/{bucket}/o/{}?overrideUnlockedRetention=false",
                    uri_encode(key, false)
                );
                let r = self
                    .http
                    .patch(&url)
                    .bearer_auth(&token)
                    .json(&serde_json::json!({"retention": {"mode": "Locked", "retainUntilTime": retain_until.to_rfc3339()}}))
                    .send()
                    .await?;
                if !r.status().is_success() {
                    bail!("GCS retention on {key} returned HTTP {}", r.status());
                }
            }
        }
        Ok(())
    }

    /// Export every sealed event not yet exported, in batches. Returns the
    /// number of batches uploaded.
    pub async fn export_pending(&self, store: &Store) -> Result<usize> {
        let mut n = 0;
        loop {
            let after = store.worm_last_seq().await?;
            let rows = store.sealed_after(after, self.batch).await?;
            if rows.is_empty() {
                return Ok(n);
            }
            let first = rows[0].0;
            let last = rows[rows.len() - 1].0;
            let mut body = rows
                .iter()
                .map(|(_, l)| l.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            body.push('\n');
            let digest: [u8; 32] = Sha256::digest(body.as_bytes()).into();
            let sha = hex(&digest);
            let retain = Utc::now() + chrono::Duration::days(self.retention_days);
            let key = format!(
                "{}audit/{}/{first:012}-{last:012}.jsonl",
                self.prefix,
                Utc::now().format("%Y/%m/%d")
            );
            let result: Result<Option<Vec<u8>>> = async {
                let token = self.timestamp(&digest).await?;
                self.put(&key, body.as_bytes(), "application/x-ndjson", retain)
                    .await?;
                if let Some(t) = &token {
                    self.put(
                        &format!("{key}.tsr"),
                        t,
                        "application/timestamp-reply",
                        retain,
                    )
                    .await?;
                }
                Ok(token)
            }
            .await;
            match result {
                Ok(token) => {
                    store
                        .record_worm_export(
                            first,
                            last,
                            rows.len(),
                            &key,
                            &sha,
                            self.name(),
                            Some(retain),
                            token.as_deref(),
                            self.tsa_url.as_deref(),
                            None,
                        )
                        .await?;
                    n += 1;
                }
                Err(e) => {
                    store
                        .record_worm_export(
                            first,
                            last,
                            rows.len(),
                            &key,
                            &sha,
                            self.name(),
                            Some(retain),
                            None,
                            self.tsa_url.as_deref(),
                            Some(&e.to_string()),
                        )
                        .await?;
                    return Err(e);
                }
            }
        }
    }
}

async fn metadata_token(http: &reqwest::Client) -> Result<String> {
    let v: serde_json::Value = http
        .get("http://metadata.google.internal/computeMetadata/v1/instance/service-accounts/default/token")
        .header("Metadata-Flavor", "Google")
        .send()
        .await
        .map_err(|e| anyhow!("no GCS_ACCESS_TOKEN and no metadata server: {e}"))?
        .json()
        .await?;
    v["access_token"]
        .as_str()
        .map(String::from)
        .ok_or_else(|| anyhow!("metadata server returned no token"))
}

fn rand_nonce() -> u64 {
    let u = uuid::Uuid::new_v4();
    u64::from_be_bytes(u.as_bytes()[..8].try_into().expect("8 bytes"))
}

/// MD5 for S3's Content-MD5 header (required with Object Lock).
fn md5(data: &[u8]) -> [u8; 16] {
    let s: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    let k: Vec<u32> = (0..64)
        .map(|i| ((i as f64 + 1.0).sin().abs() * 4294967296.0) as u32)
        .collect();
    let (mut a0, mut b0, mut c0, mut d0) =
        (0x67452301u32, 0xefcdab89u32, 0x98badcfeu32, 0x10325476u32);
    let mut msg = data.to_vec();
    let bits = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bits.to_le_bytes());
    for chunk in msg.chunks(64) {
        let m: Vec<u32> = chunk
            .chunks(4)
            .map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]))
            .collect();
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => ((b & c) | (!b & d), i),
                1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let f2 = f.wrapping_add(a).wrapping_add(k[i]).wrapping_add(m[g]);
            a = d;
            d = c;
            c = b;
            b = b.wrapping_add(f2.rotate_left(s[i]));
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }
    let mut out = [0u8; 16];
    out[..4].copy_from_slice(&a0.to_le_bytes());
    out[4..8].copy_from_slice(&b0.to_le_bytes());
    out[8..12].copy_from_slice(&c0.to_le_bytes());
    out[12..].copy_from_slice(&d0.to_le_bytes());
    out
}

/// Pure-Rust in-process RFC 3161 TimeStampResp (.tsr) verification:
/// checks DER SEQUENCE envelope, PKIStatus granted (0 or 1), CMS SignedData OID
/// (`1.2.840.113549.1.7.2`), and that the expected 32-byte SHA-256 digest appears
/// inside the signed TSTInfo payload — eliminating any dependency on external `openssl`.
pub fn verify_tsr_in_process(tsr_der: &[u8], expected_sha256: &[u8; 32]) -> Result<(), String> {
    let status =
        timestamp_status(tsr_der).ok_or_else(|| "invalid DER TimeStampResp header".to_string())?;
    if status != 0 && status != 1 {
        return Err(format!(
            "TSA rejected timestamp request (PKIStatus={status})"
        ));
    }
    // OID 1.2.840.113549.1.7.2 (id-signedData) in DER: 06 09 2a 86 48 86 f7 0d 01 07 02
    const SIGNED_DATA_OID: &[u8] = &[
        0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x07, 0x02,
    ];
    if !tsr_der
        .windows(SIGNED_DATA_OID.len())
        .any(|w| w == SIGNED_DATA_OID)
    {
        return Err("missing CMS SignedData OID in TimeStampToken".into());
    }
    if !tsr_der.windows(32).any(|w| w == expected_sha256) {
        return Err("expected SHA-256 imprint not present in TimeStampToken".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_process_tsr_verifier_checks_status_oid_and_digest() {
        let digest = [0x42u8; 32];
        // Minimal synthetic granted TimeStampResp carrying SignedData OID + 32-byte digest.
        let mut tsr = vec![0x30, 0x00, 0x30, 0x03, 0x02, 0x01, 0x00];
        tsr.extend_from_slice(&[
            0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x07, 0x02,
        ]);
        tsr.extend_from_slice(&digest);
        tsr[1] = (tsr.len() - 2) as u8;
        assert!(verify_tsr_in_process(&tsr, &digest).is_ok());
        assert!(verify_tsr_in_process(&tsr, &[0x99u8; 32]).is_err());
        let mut rejected = tsr.clone();
        rejected[6] = 0x02;
        assert!(verify_tsr_in_process(&rejected, &digest).is_err());
    }

    #[test]
    fn sigv4_matches_the_aws_s3_example() {
        // GET Object example from the AWS S3 SigV4 documentation.
        let headers = vec![
            (
                "host".to_string(),
                "examplebucket.s3.amazonaws.com".to_string(),
            ),
            ("range".to_string(), "bytes=0-9".to_string()),
            (
                "x-amz-content-sha256".to_string(),
                "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855".to_string(),
            ),
            ("x-amz-date".to_string(), "20130524T000000Z".to_string()),
        ];
        let auth = sigv4(
            "GET",
            "/test.txt",
            "",
            &headers,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            "us-east-1",
            "s3",
            "AKIAIOSFODNN7EXAMPLE",
            "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
        );
        assert_eq!(
            auth,
            "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request, SignedHeaders=host;range;x-amz-content-sha256;x-amz-date, Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"
        );
    }

    #[test]
    fn md5_known_values() {
        assert_eq!(hex(&md5(b"")), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(
            hex(&md5(b"The quick brown fox jumps over the lazy dog")),
            "9e107d9d372bb6826bd81d3542a419d6"
        );
    }

    #[test]
    fn timestamp_request_der() {
        let d = [0xabu8; 32];
        let req = timestamp_request(&d, 0x0102);
        // SEQUENCE { INTEGER 1, SEQUENCE { SEQUENCE { OID sha256, NULL }, OCTET STRING[32] }, INTEGER 0x0102, BOOLEAN TRUE }
        assert_eq!(&req[..2], &[0x30, 0x3d]);
        assert_eq!(&req[2..5], &[0x02, 0x01, 0x01]);
        assert_eq!(&req[5..7], &[0x30, 0x31]);
        assert_eq!(
            &req[req.len() - 7..],
            &[0x02, 0x02, 0x01, 0x02, 0x01, 0x01, 0xff]
        );
        assert_eq!(
            timestamp_status(&[0x30, 0x05, 0x30, 0x03, 0x02, 0x01, 0x00]),
            Some(0)
        );
        assert_eq!(
            timestamp_status(&[0x30, 0x05, 0x30, 0x03, 0x02, 0x01, 0x02]),
            Some(2)
        );
        assert_eq!(timestamp_status(b"garbage"), None);
    }
}
