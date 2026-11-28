//! Operators, wall crossings and the hash-chained audit log.

use cadre_core::{Classification, NewProject};
use cadre_store::testing::TestDb;
use cadre_store::NewEvent;
use serde_json::json;

#[tokio::test]
async fn operators_authenticate_by_token_and_wall_crossings_raise_clearance() {
    let db = TestDb::new().await.unwrap();
    let s = db.store.clone();
    assert!(!s.operators_exist().await.unwrap());
    let (ana, token) = s
        .create_operator("ana", "analyst", Classification::Internal, "admin")
        .await
        .unwrap();
    assert!(s.operators_exist().await.unwrap());
    assert!(s
        .create_operator("x", "superuser", Classification::Internal, "admin")
        .await
        .is_err());
    assert_eq!(s.authenticate(&token).await.unwrap().unwrap().id, ana.id);
    assert!(s.authenticate("cadre_wrong").await.unwrap().is_none());

    let p = s
        .create_project(&NewProject::new("deal", "g"), "t")
        .await
        .unwrap();
    assert_eq!(
        s.effective_clearance(ana.id, ana.clearance, p.id)
            .await
            .unwrap(),
        Classification::Internal
    );
    let crossing = s
        .wall_cross("ana", p.id, "joining the deal team", "compliance:cc")
        .await
        .unwrap();
    assert_eq!(
        s.effective_clearance(ana.id, ana.clearance, p.id)
            .await
            .unwrap(),
        Classification::Restricted
    );
    s.end_wall_crossing(crossing, "compliance:cc")
        .await
        .unwrap();
    assert_eq!(
        s.effective_clearance(ana.id, ana.clearance, p.id)
            .await
            .unwrap(),
        Classification::Internal
    );

    s.set_operator_active("ana", false, "admin").await.unwrap();
    assert!(
        s.authenticate(&token).await.unwrap().is_none(),
        "disabled operators cannot sign in"
    );
    db.cleanup().await.unwrap();
}

#[tokio::test]
async fn audit_chain_seals_events_and_detects_tampering() {
    let db = TestDb::new().await.unwrap();
    let s = db.store.clone();
    let p = s
        .create_project(&NewProject::new("audit", "g"), "t")
        .await
        .unwrap();
    for i in 0..25 {
        s.log(
            NewEvent::new("test_event", "t")
                .project(p.id)
                .payload(json!({"i": i, "nested": {"b": 1, "a": [1, 2]}})),
        )
        .await
        .unwrap();
    }
    let sink = std::env::temp_dir().join(format!("cadre-audit-{}", uuid::Uuid::new_v4().simple()));
    let mut sealed = 0;
    loop {
        let n = s.seal_events(0.0, 10, Some(&sink)).await.unwrap();
        if n == 0 {
            break;
        }
        sealed += n;
    }
    assert!(sealed >= 26, "{sealed}");
    let r = s.verify_audit_chain().await.unwrap();
    assert!(r.ok, "{r:?}");
    assert_eq!(r.verified, sealed as i64);
    let lines: usize = std::fs::read_dir(&sink)
        .unwrap()
        .map(|f| {
            std::fs::read_to_string(f.unwrap().path())
                .unwrap()
                .lines()
                .count()
        })
        .sum();
    assert_eq!(
        lines, sealed,
        "every sealed event is in the write-once sink"
    );

    // New events extend the chain.
    s.log(NewEvent::new("later", "t").project(p.id))
        .await
        .unwrap();
    s.seal_events(0.0, 100, None).await.unwrap();
    assert!(s.verify_audit_chain().await.unwrap().ok);

    // A superuser disables the append-only trigger and edits history: the chain breaks.
    sqlx::query("ALTER TABLE events DISABLE TRIGGER events_no_update")
        .execute(&s.pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE events SET payload = '{\"i\": 999}' WHERE id = (SELECT min(id) + 5 FROM events)",
    )
    .execute(&s.pool)
    .await
    .unwrap();
    sqlx::query("ALTER TABLE events ENABLE TRIGGER events_no_update")
        .execute(&s.pool)
        .await
        .unwrap();
    let r = s.verify_audit_chain().await.unwrap();
    assert!(!r.ok);
    assert!(r.first_problem.unwrap().contains("edited"));
    // Seals themselves are append-only.
    assert!(sqlx::query("DELETE FROM event_seals")
        .execute(&s.pool)
        .await
        .is_err());
    db.cleanup().await.unwrap();
}
