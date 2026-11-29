//! Mechanical comparison of ensemble members' answers.
//!
//! Each member's verified claims are keyed by (entity, metric, period end).
//! For every key reported by two or more members the values are compared:
//! within `tolerance` (relative) they agree; otherwise it is a disagreement
//! the judge must resolve. Keys only one member found are listed as unique
//! findings, which are often where one member read a source the others missed.

use std::collections::BTreeMap;

use serde::Serialize;
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct MemberClaim {
    pub claim_id: Uuid,
    pub entity: Option<Uuid>,
    pub metric: Option<String>,
    pub period_end: Option<chrono::NaiveDate>,
    pub value: Option<f64>,
    pub unit: Option<String>,
    pub verified: bool,
}

#[derive(Debug, Clone)]
pub struct Member {
    pub index: i32,
    pub task_id: Uuid,
    pub model: Option<String>,
    pub done: bool,
    pub claims: Vec<MemberClaim>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Reading {
    pub member: i32,
    pub value: f64,
    pub unit: Option<String>,
    pub claim_id: Uuid,
}

#[derive(Debug, Clone, Serialize)]
pub struct KeyResult {
    pub entity: Option<Uuid>,
    pub metric: String,
    pub period_end: Option<chrono::NaiveDate>,
    pub readings: Vec<Reading>,
    /// (max - min) / max(|max|, |min|)
    pub spread: f64,
    pub median: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub members: usize,
    pub members_done: usize,
    pub agreements: Vec<KeyResult>,
    pub disagreements: Vec<KeyResult>,
    pub unique: Vec<KeyResult>,
    /// Share of multiply-reported keys on which members agree.
    pub agreement_rate: Option<f64>,
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.total_cmp(b));
    let n = v.len();
    if n == 0 {
        0.0
    } else if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    }
}

pub fn compare(members: &[Member], tolerance: f64) -> Report {
    type Key = (Option<Uuid>, String, Option<chrono::NaiveDate>);
    let mut by_key: BTreeMap<Key, Vec<Reading>> = BTreeMap::new();
    for m in members {
        // One reading per member per key: the last verified claim wins.
        let mut mine: BTreeMap<Key, Reading> = BTreeMap::new();
        for c in m.claims.iter().filter(|c| c.verified) {
            let (Some(metric), Some(v)) = (c.metric.clone(), c.value) else {
                continue;
            };
            mine.insert(
                (c.entity, metric, c.period_end),
                Reading {
                    member: m.index,
                    value: v,
                    unit: c.unit.clone(),
                    claim_id: c.claim_id,
                },
            );
        }
        for (k, r) in mine {
            by_key.entry(k).or_default().push(r);
        }
    }
    let mut agreements = vec![];
    let mut disagreements = vec![];
    let mut unique = vec![];
    for ((entity, metric, period_end), readings) in by_key {
        let vals: Vec<f64> = readings.iter().map(|r| r.value).collect();
        let max = vals.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        let min = vals.iter().cloned().fold(f64::INFINITY, f64::min);
        let denom = max.abs().max(min.abs());
        let spread = if denom == 0.0 {
            0.0
        } else {
            (max - min) / denom
        };
        let kr = KeyResult {
            entity,
            metric,
            period_end,
            readings,
            spread: (spread * 10_000.0).round() / 10_000.0,
            median: median(vals),
        };
        if kr.readings.len() < 2 {
            unique.push(kr);
        } else if spread <= tolerance {
            agreements.push(kr);
        } else {
            disagreements.push(kr);
        }
    }
    disagreements.sort_by(|a, b| b.spread.total_cmp(&a.spread));
    let multi = agreements.len() + disagreements.len();
    Report {
        members: members.len(),
        members_done: members.iter().filter(|m| m.done).count(),
        agreement_rate: (multi > 0).then(|| agreements.len() as f64 / multi as f64),
        agreements,
        disagreements,
        unique,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claim(metric: &str, v: f64) -> MemberClaim {
        MemberClaim {
            claim_id: Uuid::new_v4(),
            entity: None,
            metric: Some(metric.into()),
            period_end: None,
            value: Some(v),
            unit: None,
            verified: true,
        }
    }

    #[test]
    fn finds_agreement_disagreement_and_unique() {
        let ms = vec![
            Member {
                index: 0,
                task_id: Uuid::new_v4(),
                model: None,
                done: true,
                claims: vec![
                    claim("revenue", 1250.0),
                    claim("gross_margin", 0.56),
                    claim("backlog", 900.0),
                ],
            },
            Member {
                index: 1,
                task_id: Uuid::new_v4(),
                model: None,
                done: true,
                claims: vec![claim("revenue", 1251.0), claim("gross_margin", 0.48)],
            },
            Member {
                index: 2,
                task_id: Uuid::new_v4(),
                model: None,
                done: true,
                claims: vec![
                    claim("revenue", 1249.0),
                    MemberClaim {
                        verified: false,
                        ..claim("gross_margin", 0.9)
                    },
                ],
            },
        ];
        let r = compare(&ms, 0.02);
        assert_eq!(r.agreements.len(), 1);
        assert_eq!(r.agreements[0].metric, "revenue");
        assert_eq!(r.agreements[0].readings.len(), 3);
        assert_eq!(r.disagreements.len(), 1);
        assert_eq!(r.disagreements[0].metric, "gross_margin");
        assert_eq!(
            r.disagreements[0].readings.len(),
            2,
            "unverified claims are ignored"
        );
        assert_eq!(r.unique.len(), 1);
        assert_eq!(r.agreement_rate, Some(0.5));
    }
}
