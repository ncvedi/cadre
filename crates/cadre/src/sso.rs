//! Single sign-on (OpenID Connect) and short-lived session tokens.
//!
//! Works with any OIDC identity provider: Okta, Microsoft Entra ID, Google
//! Workspace, Auth0, Keycloak. (SAML-only providers connect through their
//! OIDC bridge; all three named above speak OIDC natively.)
//!
//! Flow: `GET /auth/oidc/login` redirects to the IdP with PKCE (S256), state
//! and nonce. `GET /auth/oidc/callback` exchanges the code, verifies the ID
//! token's signature against the IdP's JWKS (RS256/ES256), issuer, audience,
//! expiry and nonce, maps the user's groups to a cadre role and clearance, and
//! issues a short-lived cadre access token (HS256 JWT, default 15 minutes)
//! plus an HttpOnly refresh cookie (default 8 hours) for `POST /auth/refresh`.
//! API calls present the access token as `Authorization: Bearer <jwt>`.
//!
//! Config:
//! - `CADRE_OIDC_ISSUER`, `CADRE_OIDC_CLIENT_ID`, `CADRE_OIDC_CLIENT_SECRET`,
//!   `CADRE_OIDC_REDIRECT_URL` (…/auth/oidc/callback)
//! - `CADRE_OIDC_GROUP_MAP`: `{"Research-PMs": {"role": "pm", "clearance": "confidential"}, ...}`;
//!   a user in several groups gets the most privileged role and highest clearance;
//!   a user in none is refused.
//! - `CADRE_OIDC_GROUPS_CLAIM` (default `groups`; Entra may use `roles`)
//! - `CADRE_JWT_SECRET` (required, 32+ bytes), `CADRE_JWT_TTL_SECS` (900),
//!   `CADRE_REFRESH_TTL_SECS` (28800)

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine;
use cadre_core::Classification;
use jsonwebtoken::{
    decode, decode_header, encode, Algorithm, DecodingKey, EncodingKey, Header, Validation,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;

use crate::server::{App, St};

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Grant {
    pub role: String,
    pub clearance: Classification,
}

#[derive(Clone)]
pub struct SsoConfig {
    pub issuer: String,
    pub client_id: String,
    pub client_secret: String,
    pub redirect_url: String,
    pub groups_claim: String,
    pub group_map: BTreeMap<String, Grant>,
}

/// Session tokens cadre issues (to SSO users).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionClaims {
    pub sub: String,
    pub role: String,
    pub clearance: Classification,
    pub iss: String,
    pub exp: i64,
    pub iat: i64,
    /// "access" or "refresh".
    pub typ: String,
    #[serde(default)]
    pub idp_sub: String,
}

pub struct Sso {
    pub cfg: Option<SsoConfig>,
    secret: Option<Vec<u8>>,
    pub ttl: i64,
    pub refresh_ttl: i64,
    http: reqwest::Client,
    pending: Mutex<HashMap<String, (String, String, i64)>>, // state -> (verifier, nonce, created)
    discovery: Mutex<Option<Value>>,
}

const ROLE_RANK: [&str; 5] = ["viewer", "analyst", "compliance", "pm", "admin"];

fn b64(b: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
}

fn random_token() -> String {
    let a = uuid::Uuid::new_v4();
    let b = uuid::Uuid::new_v4();
    b64(&[a.as_bytes().as_slice(), b.as_bytes().as_slice()].concat())
}

impl Sso {
    pub fn from_env() -> Self {
        let secret = std::env::var("CADRE_JWT_SECRET")
            .ok()
            .filter(|s| s.len() >= 32)
            .map(|s| s.into_bytes());
        if std::env::var("CADRE_JWT_SECRET").is_ok() && secret.is_none() {
            tracing::error!(
                "CADRE_JWT_SECRET must be at least 32 bytes; session tokens are disabled"
            );
        }
        let cfg = (|| -> Option<SsoConfig> {
            Some(SsoConfig {
                issuer: std::env::var("CADRE_OIDC_ISSUER")
                    .ok()?
                    .trim_end_matches('/')
                    .to_string(),
                client_id: std::env::var("CADRE_OIDC_CLIENT_ID").ok()?,
                client_secret: std::env::var("CADRE_OIDC_CLIENT_SECRET").unwrap_or_default(),
                redirect_url: std::env::var("CADRE_OIDC_REDIRECT_URL").ok()?,
                groups_claim: std::env::var("CADRE_OIDC_GROUPS_CLAIM")
                    .unwrap_or_else(|_| "groups".into()),
                group_map: std::env::var("CADRE_OIDC_GROUP_MAP")
                    .ok()
                    .and_then(|v| serde_json::from_str(&v).ok())
                    .unwrap_or_default(),
            })
        })();
        Self::new(cfg, secret)
    }

    pub fn new(cfg: Option<SsoConfig>, secret: Option<Vec<u8>>) -> Self {
        Sso {
            cfg,
            secret,
            ttl: std::env::var("CADRE_JWT_TTL_SECS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(900),
            refresh_ttl: std::env::var("CADRE_REFRESH_TTL_SECS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(28_800),
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(15))
                .build()
                .expect("http client"),
            pending: Mutex::new(HashMap::new()),
            discovery: Mutex::new(None),
        }
    }

    pub fn enabled(&self) -> bool {
        self.cfg.is_some() && self.secret.is_some()
    }

    pub fn tokens_enabled(&self) -> bool {
        self.secret.is_some()
    }

    pub fn issue(
        &self,
        name: &str,
        role: &str,
        clearance: Classification,
        typ: &str,
        idp_sub: &str,
    ) -> Result<String> {
        let secret = self
            .secret
            .as_ref()
            .ok_or_else(|| anyhow!("CADRE_JWT_SECRET is not set"))?;
        let now = chrono::Utc::now().timestamp();
        let c = SessionClaims {
            sub: name.into(),
            role: role.into(),
            clearance,
            iss: "cadre".into(),
            iat: now,
            exp: now
                + if typ == "refresh" {
                    self.refresh_ttl
                } else {
                    self.ttl
                },
            typ: typ.into(),
            idp_sub: idp_sub.into(),
        };
        Ok(encode(
            &Header::new(Algorithm::HS256),
            &c,
            &EncodingKey::from_secret(secret),
        )?)
    }

    /// Verify a cadre session token of the given type.
    pub fn verify(&self, token: &str, typ: &str) -> Result<SessionClaims> {
        let secret = self
            .secret
            .as_ref()
            .ok_or_else(|| anyhow!("session tokens are not enabled"))?;
        let mut v = Validation::new(Algorithm::HS256);
        v.set_issuer(&["cadre"]);
        v.leeway = 5;
        let c = decode::<SessionClaims>(token, &DecodingKey::from_secret(secret), &v)?.claims;
        if c.typ != typ {
            bail!("wrong token type");
        }
        if !ROLE_RANK.contains(&c.role.as_str()) {
            bail!("unknown role in token");
        }
        Ok(c)
    }

    /// Most privileged role and highest clearance across the user's groups.
    pub fn map_groups(&self, groups: &[String]) -> Option<Grant> {
        let cfg = self.cfg.as_ref()?;
        let mut best: Option<Grant> = None;
        for g in groups {
            if let Some(grant) = cfg.group_map.get(g) {
                let rank = |r: &str| ROLE_RANK.iter().position(|x| *x == r).unwrap_or(0);
                best = Some(match best {
                    None => grant.clone(),
                    Some(b) => Grant {
                        role: if rank(&grant.role) > rank(&b.role) {
                            grant.role.clone()
                        } else {
                            b.role
                        },
                        clearance: b.clearance.max(grant.clearance),
                    },
                });
            }
        }
        best
    }

    async fn discover(&self) -> Result<Value> {
        let cfg = self
            .cfg
            .as_ref()
            .ok_or_else(|| anyhow!("SSO is not configured"))?;
        if let Some(d) = self.discovery.lock().await.clone() {
            return Ok(d);
        }
        let d: Value = self
            .http
            .get(format!("{}/.well-known/openid-configuration", cfg.issuer))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        *self.discovery.lock().await = Some(d.clone());
        Ok(d)
    }

    pub async fn login_url(&self) -> Result<String> {
        let cfg = self
            .cfg
            .as_ref()
            .ok_or_else(|| anyhow!("SSO is not configured"))?;
        let d = self.discover().await?;
        let auth = d["authorization_endpoint"]
            .as_str()
            .ok_or_else(|| anyhow!("discovery has no authorization_endpoint"))?;
        let state = random_token();
        let nonce = random_token();
        let verifier = random_token() + &random_token();
        let challenge = b64(&Sha256::digest(verifier.as_bytes()));
        let now = chrono::Utc::now().timestamp();
        {
            let mut p = self.pending.lock().await;
            p.retain(|_, (_, _, t)| now - *t < 600);
            p.insert(state.clone(), (verifier, nonce.clone(), now));
        }
        let mut u = url::Url::parse(auth)?;
        u.query_pairs_mut()
            .append_pair("response_type", "code")
            .append_pair("client_id", &cfg.client_id)
            .append_pair("redirect_uri", &cfg.redirect_url)
            .append_pair("scope", "openid email profile groups")
            .append_pair("state", &state)
            .append_pair("nonce", &nonce)
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256");
        Ok(u.to_string())
    }

    /// Exchange the code and verify the ID token. Returns (name, email, subject, groups).
    pub async fn complete(
        &self,
        code: &str,
        state: &str,
    ) -> Result<(String, Option<String>, String, Vec<String>)> {
        let cfg = self
            .cfg
            .as_ref()
            .ok_or_else(|| anyhow!("SSO is not configured"))?;
        let (verifier, nonce, _) = self
            .pending
            .lock()
            .await
            .remove(state)
            .ok_or_else(|| anyhow!("unknown or expired login state"))?;
        let d = self.discover().await?;
        let token_ep = d["token_endpoint"]
            .as_str()
            .ok_or_else(|| anyhow!("discovery has no token_endpoint"))?;
        let r: Value = self
            .http
            .post(token_ep)
            .form(&[
                ("grant_type", "authorization_code"),
                ("code", code),
                ("redirect_uri", cfg.redirect_url.as_str()),
                ("client_id", cfg.client_id.as_str()),
                ("client_secret", cfg.client_secret.as_str()),
                ("code_verifier", verifier.as_str()),
            ])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let id_token = r["id_token"]
            .as_str()
            .ok_or_else(|| anyhow!("the token response has no id_token"))?;
        let header = decode_header(id_token)?;
        let jwks: jsonwebtoken::jwk::JwkSet = self
            .http
            .get(
                d["jwks_uri"]
                    .as_str()
                    .ok_or_else(|| anyhow!("no jwks_uri"))?,
            )
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let jwk = match &header.kid {
            Some(k) => jwks.find(k).ok_or_else(|| anyhow!("no JWK with kid {k}"))?,
            None => jwks.keys.first().ok_or_else(|| anyhow!("empty JWKS"))?,
        };
        if !matches!(
            header.alg,
            Algorithm::RS256
                | Algorithm::RS384
                | Algorithm::RS512
                | Algorithm::ES256
                | Algorithm::ES384
                | Algorithm::PS256
        ) {
            bail!("ID token algorithm {:?} is not accepted", header.alg);
        }
        let mut v = Validation::new(header.alg);
        v.set_issuer(&[&cfg.issuer, &format!("{}/", cfg.issuer)]);
        v.set_audience(&[&cfg.client_id]);
        v.leeway = 60;
        let claims: Value = decode::<Value>(id_token, &DecodingKey::from_jwk(jwk)?, &v)?.claims;
        if claims["nonce"].as_str() != Some(nonce.as_str()) {
            bail!("ID token nonce mismatch");
        }
        let sub = claims["sub"]
            .as_str()
            .ok_or_else(|| anyhow!("ID token has no sub"))?
            .to_string();
        let email = claims["email"].as_str().map(String::from);
        let name = email
            .clone()
            .or_else(|| claims["preferred_username"].as_str().map(String::from))
            .or_else(|| claims["name"].as_str().map(String::from))
            .unwrap_or_else(|| sub.clone());
        let groups: Vec<String> = match &claims[cfg.groups_claim.as_str()] {
            Value::Array(a) => a
                .iter()
                .filter_map(|g| g.as_str().map(String::from))
                .collect(),
            Value::String(s) => vec![s.clone()],
            _ => vec![],
        };
        Ok((name, email, sub, groups))
    }
}

pub(crate) fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/auth/oidc/login", get(login))
        .route("/auth/oidc/callback", get(callback))
        .route("/auth/refresh", post(refresh))
}

fn err(code: StatusCode, msg: &str) -> Response {
    (code, Json(json!({"error": msg}))).into_response()
}

async fn login(State(app): St) -> Response {
    if !app.sso.enabled() {
        return err(StatusCode::NOT_FOUND, "SSO is not configured");
    }
    match app.sso.login_url().await {
        Ok(u) => Redirect::to(&u).into_response(),
        Err(e) => err(StatusCode::BAD_GATEWAY, &e.to_string()),
    }
}

#[derive(Deserialize)]
struct CallbackQ {
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

fn cookie(name: &str, value: &str, max_age: i64) -> String {
    let secure = std::env::var("CADRE_COOKIE_INSECURE")
        .map(|v| v != "1")
        .unwrap_or(true);
    format!(
        "{name}={value}; Path=/auth; HttpOnly; SameSite=Strict; Max-Age={max_age}{}",
        if secure { "; Secure" } else { "" }
    )
}

async fn callback(State(app): St, Query(q): Query<CallbackQ>) -> Response {
    if let Some(e) = q.error {
        return err(
            StatusCode::UNAUTHORIZED,
            &format!("identity provider refused the sign-in: {e}"),
        );
    }
    let (Some(code), Some(state)) = (q.code, q.state) else {
        return err(StatusCode::BAD_REQUEST, "missing code or state");
    };
    let (name, email, sub, groups) = match app.sso.complete(&code, &state).await {
        Ok(x) => x,
        Err(e) => return err(StatusCode::UNAUTHORIZED, &format!("sign-in failed: {e}")),
    };
    let Some(grant) = app.sso.map_groups(&groups) else {
        return err(
            StatusCode::FORBIDDEN,
            &format!("{name} is not in any group mapped to a cadre role"),
        );
    };
    // A disabled operator of the same name stays locked out.
    if let Ok(ops) = app.deps.store.list_operators().await {
        if ops.iter().any(|o| o.name == name && !o.active) {
            return err(StatusCode::FORBIDDEN, "this account is disabled in cadre");
        }
    }
    let issuer = app
        .sso
        .cfg
        .as_ref()
        .map(|c| c.issuer.clone())
        .unwrap_or_default();
    let _ = sqlx::query(
        "INSERT INTO sso_identities (issuer, subject, email, name, role, clearance, groups) VALUES ($1, $2, $3, $4, $5, $6, $7)
         ON CONFLICT (issuer, subject) DO UPDATE SET email = EXCLUDED.email, name = EXCLUDED.name, role = EXCLUDED.role,
             clearance = EXCLUDED.clearance, groups = EXCLUDED.groups, last_seen = now()",
    )
    .bind(&issuer)
    .bind(&sub)
    .bind(&email)
    .bind(&name)
    .bind(&grant.role)
    .bind(grant.clearance.as_i16())
    .bind(&groups)
    .execute(&app.deps.store.pool)
    .await;
    let _ = app
        .deps
        .store
        .log(cadre_store::NewEvent::new("sso_login", format!("human:{name}")).payload(json!({"issuer": issuer, "subject": sub, "role": grant.role, "clearance": grant.clearance, "groups": groups})))
        .await;
    let (Ok(access), Ok(refresh)) = (
        app.sso
            .issue(&name, &grant.role, grant.clearance, "access", &sub),
        app.sso
            .issue(&name, &grant.role, grant.clearance, "refresh", &sub),
    ) else {
        return err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "could not issue a session",
        );
    };
    // The access token goes to the Control Room in the URL fragment (never sent to servers).
    (
        StatusCode::FOUND,
        [
            (header::LOCATION, format!("/#sso_token={access}")),
            (
                header::SET_COOKIE,
                cookie("cadre_refresh", &refresh, app.sso.refresh_ttl),
            ),
        ],
    )
        .into_response()
}

async fn refresh(State(app): St, h: HeaderMap) -> Response {
    let token = h
        .get(header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .and_then(|c| {
            c.split(';')
                .map(str::trim)
                .find_map(|kv| kv.strip_prefix("cadre_refresh="))
        })
        .map(String::from);
    let Some(token) = token else {
        return err(StatusCode::UNAUTHORIZED, "no refresh session");
    };
    let claims = match app.sso.verify(&token, "refresh") {
        Ok(c) => c,
        Err(_) => {
            return err(
                StatusCode::UNAUTHORIZED,
                "the refresh session has expired; sign in again",
            )
        }
    };
    if let Ok(ops) = app.deps.store.list_operators().await {
        if ops.iter().any(|o| o.name == claims.sub && !o.active) {
            return err(StatusCode::FORBIDDEN, "this account is disabled in cadre");
        }
    }
    match app.sso.issue(
        &claims.sub,
        &claims.role,
        claims.clearance,
        "access",
        &claims.idp_sub,
    ) {
        Ok(t) => Json(json!({"token": t, "expires_in": app.sso.ttl})).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sso() -> Sso {
        let map: BTreeMap<String, Grant> = serde_json::from_value(json!({
            "Research": {"role": "analyst", "clearance": "confidential"},
            "PMs": {"role": "pm", "clearance": "confidential"},
            "Compliance": {"role": "compliance", "clearance": "restricted"}
        }))
        .unwrap();
        Sso::new(
            Some(SsoConfig {
                issuer: "https://idp".into(),
                client_id: "c".into(),
                client_secret: "s".into(),
                redirect_url: "http://x/cb".into(),
                groups_claim: "groups".into(),
                group_map: map,
            }),
            Some(b"0123456789abcdef0123456789abcdef".to_vec()),
        )
    }

    #[test]
    fn groups_map_to_most_privileged_role_and_highest_clearance() {
        let s = sso();
        let g = s
            .map_groups(&["Research".into(), "Compliance".into()])
            .unwrap();
        assert_eq!(
            (g.role.as_str(), g.clearance),
            ("compliance", Classification::Restricted)
        );
        let g = s.map_groups(&["PMs".into(), "Research".into()]).unwrap();
        assert_eq!(g.role, "pm");
        assert!(s.map_groups(&["Marketing".into()]).is_none());
    }

    #[test]
    fn session_tokens_round_trip_and_reject_tampering() {
        let s = sso();
        let t = s
            .issue(
                "alice@firm.com",
                "pm",
                Classification::Confidential,
                "access",
                "sub1",
            )
            .unwrap();
        let c = s.verify(&t, "access").unwrap();
        assert_eq!((c.sub.as_str(), c.role.as_str()), ("alice@firm.com", "pm"));
        assert!(s.verify(&t, "refresh").is_err(), "type is checked");
        let mut parts: Vec<&str> = t.split('.').collect();
        let forged = b64(br#"{"sub":"mallory","role":"admin","clearance":"restricted","iss":"cadre","exp":9999999999,"iat":0,"typ":"access"}"#);
        parts[1] = &forged;
        assert!(
            s.verify(&parts.join("."), "access").is_err(),
            "signature is checked"
        );
        let other = Sso::new(None, Some(b"another-secret-another-secret-123".to_vec()));
        assert!(other.verify(&t, "access").is_err());
    }
}

#[cfg(test)]
mod e2e {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use base64::Engine;
    use cadre_agent::{Deps, Orchestrator, Settings};
    use cadre_core::{ModelProvider, Roles};
    use cadre_gateway::{
        LocalSandbox, MockProvider, ModelGateway, Prices, ToolConfig, ToolGateway, Workspaces,
    };
    use cadre_store::testing::TestDb;
    use serde_json::{json, Value};
    use sha2::{Digest, Sha256};

    use super::{Sso, SsoConfig};
    use crate::server::{router, App};

    #[derive(Clone, Default)]
    struct Idp {
        challenge: Arc<Mutex<String>>,
        nonce: Arc<Mutex<String>>,
        groups: Arc<Mutex<Vec<String>>>,
    }

    fn openssl_key() -> Option<(Vec<u8>, String)> {
        let dir = std::env::temp_dir().join(format!("cadre-idp-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).ok()?;
        let pem = dir.join("k.pem");
        let ok = std::process::Command::new("openssl")
            .args(["genrsa", "-out", pem.to_str()?, "2048"])
            .output()
            .ok()?
            .status
            .success();
        if !ok {
            return None;
        }
        let m = std::process::Command::new("openssl")
            .args(["rsa", "-in", pem.to_str()?, "-noout", "-modulus"])
            .output()
            .ok()?;
        let hex = String::from_utf8(m.stdout)
            .ok()?
            .trim()
            .trim_start_matches("Modulus=")
            .to_string();
        let bytes: Vec<u8> = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect();
        Some((
            std::fs::read(&pem).ok()?,
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes),
        ))
    }

    #[tokio::test]
    async fn oidc_login_maps_groups_and_issues_short_lived_tokens() {
        let Some((pem, n)) = openssl_key() else {
            eprintln!("openssl not available; skipping");
            return;
        };
        let idp = Idp::default();
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let issuer = format!("http://{}", l.local_addr().unwrap());
        let (iss2, idp2) = (issuer.clone(), idp.clone());
        let enc = jsonwebtoken::EncodingKey::from_rsa_pem(&pem).unwrap();
        let app_idp = axum::Router::new()
            .route("/.well-known/openid-configuration", axum::routing::get({
                let iss = iss2.clone();
                move || async move { axum::Json(json!({"issuer": iss, "authorization_endpoint": format!("{iss}/authorize"), "token_endpoint": format!("{iss}/token"), "jwks_uri": format!("{iss}/jwks")})) }
            }))
            .route("/jwks", axum::routing::get(move || async move { axum::Json(json!({"keys": [{"kty": "RSA", "kid": "k1", "use": "sig", "alg": "RS256", "n": n, "e": "AQAB"}]})) }))
            .route("/token", axum::routing::post(move |axum::extract::Form(f): axum::extract::Form<std::collections::HashMap<String, String>>| {
                let (idp, iss, enc) = (idp2.clone(), iss2.clone(), enc.clone());
                async move {
                    let verifier = f.get("code_verifier").cloned().unwrap_or_default();
                    let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
                    if f.get("code").map(String::as_str) != Some("good-code") || challenge != *idp.challenge.lock().unwrap() {
                        return (axum::http::StatusCode::BAD_REQUEST, axum::Json(json!({"error": "invalid_grant"})));
                    }
                    let now = chrono::Utc::now().timestamp();
                    let mut h = jsonwebtoken::Header::new(jsonwebtoken::Algorithm::RS256);
                    h.kid = Some("k1".into());
                    let id = jsonwebtoken::encode(&h, &json!({"iss": iss, "aud": "cadre-client", "sub": "00u123", "email": "pat@firm.test",
                        "nonce": *idp.nonce.lock().unwrap(), "groups": *idp.groups.lock().unwrap(), "iat": now, "exp": now + 300}), &enc).unwrap();
                    (axum::http::StatusCode::OK, axum::Json(json!({"id_token": id, "access_token": "x", "token_type": "Bearer"})))
                }
            }));
        tokio::spawn(async move { axum::serve(l, app_idp).await.unwrap() });

        let db = TestDb::new().await.unwrap();
        let store = db.store.clone();
        let providers: Vec<Arc<dyn ModelProvider>> =
            vec![Arc::new(MockProvider::new(Duration::from_millis(1)))];
        let deps = Arc::new(Deps {
            store: store.clone(),
            models: ModelGateway::new(providers, Prices::defaults()),
            tools: ToolGateway::builtin(),
            sandboxes: Arc::new(LocalSandbox),
            workspaces: Workspaces::new(std::env::temp_dir().join("cadre-sso-ws")),
            roles: Roles::defaults(),
            tool_config: ToolConfig::from_env(),
            settings: Settings::default(),
        });
        let orch = Orchestrator::scoped(deps.clone(), []);
        let cfg = SsoConfig {
            issuer: issuer.clone(),
            client_id: "cadre-client".into(),
            client_secret: "s".into(),
            redirect_url: "http://cadre/auth/oidc/callback".into(),
            groups_claim: "groups".into(),
            group_map: serde_json::from_value(json!({"Research": {"role": "analyst", "clearance": "confidential"}, "PMs": {"role": "pm", "clearance": "confidential"}})).unwrap(),
        };
        let app = Arc::new(App {
            deps,
            orch,
            sso: Arc::new(Sso::new(
                Some(cfg),
                Some(b"test-secret-test-secret-test-secret!".to_vec()),
            )),
        });
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, router(app)).await.unwrap() });
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        // An operator exists, so every API call needs a credential.
        store
            .create_operator("ops", "admin", cadre_core::Classification::Restricted, "t")
            .await
            .unwrap();

        let sign_in = |groups: Vec<&str>| {
            let (http, base, idp) = (http.clone(), base.clone(), idp.clone());
            let groups: Vec<String> = groups.into_iter().map(String::from).collect();
            async move {
                *idp.groups.lock().unwrap() = groups;
                let r = http
                    .get(format!("{base}/auth/oidc/login"))
                    .send()
                    .await
                    .unwrap();
                assert!(r.status().is_redirection());
                let loc = url::Url::parse(r.headers()["location"].to_str().unwrap()).unwrap();
                let q: std::collections::HashMap<String, String> =
                    loc.query_pairs().into_owned().collect();
                assert_eq!(q["code_challenge_method"], "S256");
                *idp.challenge.lock().unwrap() = q["code_challenge"].clone();
                *idp.nonce.lock().unwrap() = q["nonce"].clone();
                let r = http
                    .get(format!(
                        "{base}/auth/oidc/callback?code=good-code&state={}",
                        q["state"]
                    ))
                    .send()
                    .await
                    .unwrap();
                (r, q["state"].clone())
            }
        };
        // An analyst signs in.
        let (r, state) = sign_in(vec!["Research", "Marketing"]).await;
        assert_eq!(r.status(), 302, "{:?}", r.text().await);
        let loc = r.headers()["location"].to_str().unwrap().to_string();
        let cookie = r.headers()["set-cookie"].to_str().unwrap().to_string();
        assert!(cookie.starts_with("cadre_refresh=") && cookie.contains("HttpOnly"));
        let token = loc.strip_prefix("/#sso_token=").unwrap().to_string();
        let r = http
            .get(format!("{base}/api/projects"))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        let who: Value = http
            .get(format!("{base}/api/auth"))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(who["operator"]["name"], "pat@firm.test");
        assert_eq!(who["operator"]["role"], "analyst");
        let r = http
            .post(format!("{base}/api/books"))
            .bearer_auth(&token)
            .json(&json!({"name": "x", "nav": 1.0}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 403, "analysts cannot change books");
        // The login state is single-use.
        let r = http
            .get(format!(
                "{base}/auth/oidc/callback?code=good-code&state={state}"
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 401);
        // Refresh with the cookie.
        let r = http
            .post(format!("{base}/auth/refresh"))
            .header("cookie", cookie.split(';').next().unwrap())
            .send()
            .await
            .unwrap();
        let v: Value = r.json().await.unwrap();
        assert!(v["token"].as_str().unwrap().split('.').count() == 3);
        // Tampered tokens are refused.
        let bad = format!("{}x", &token[..token.len() - 1]);
        assert_eq!(
            http.get(format!("{base}/api/projects"))
                .bearer_auth(&bad)
                .send()
                .await
                .unwrap()
                .status(),
            401
        );
        // A PM may change books.
        let (r, _) = sign_in(vec!["PMs"]).await;
        let pm = r.headers()["location"]
            .to_str()
            .unwrap()
            .strip_prefix("/#sso_token=")
            .unwrap()
            .to_string();
        let r = http
            .post(format!("{base}/api/books"))
            .bearer_auth(&pm)
            .json(&json!({"name": "main", "nav": 1000000.0}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        // Nobody outside the mapped groups gets in.
        let (r, _) = sign_in(vec!["Marketing"]).await;
        assert_eq!(r.status(), 403);
        let ids: i64 = sqlx::query_scalar("SELECT count(*) FROM sso_identities")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        assert_eq!(ids, 1);
        db.cleanup().await.unwrap();
    }
}
