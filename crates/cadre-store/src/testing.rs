//! Throwaway databases for tests. Each test gets its own database, created from
//! `CADRE_TEST_ADMIN_URL` (default: the local development server) and dropped by
//! `TestDb::cleanup`.

use anyhow::Result;
use uuid::Uuid;

use crate::Store;

pub const DEFAULT_ADMIN_URL: &str = "postgres://cadre:cadre@localhost:5432/postgres";

pub struct TestDb {
    pub store: Store,
    pub name: String,
    admin_url: String,
}

fn swap_db(url: &str, db: &str) -> String {
    match url.rfind('/') {
        Some(i) => format!("{}/{}", &url[..i], db),
        None => format!("{url}/{db}"),
    }
}

impl TestDb {
    pub async fn new() -> Result<Self> {
        let admin_url =
            std::env::var("CADRE_TEST_ADMIN_URL").unwrap_or_else(|_| DEFAULT_ADMIN_URL.to_string());
        // The name carries our process id so a later run can drop databases left
        // behind by a test process that panicked or was killed.
        let pid = std::process::id();
        let name = format!(
            "cadre_t_{pid}_{}",
            &Uuid::new_v4().simple().to_string()[..10]
        );
        let admin = Store::connect(&admin_url, 1).await?;
        let existing: Vec<String> = sqlx::query_scalar(
            "SELECT datname FROM pg_database WHERE datname LIKE 'cadre\\_t\\_%'",
        )
        .fetch_all(&admin.pool)
        .await?;
        for db in existing {
            let Some(owner) = db.split('_').nth(2).and_then(|p| p.parse::<u32>().ok()) else {
                continue;
            };
            let alive = owner == pid
                || std::process::Command::new("/bin/kill")
                    .args(["-0", &owner.to_string()])
                    .stderr(std::process::Stdio::null())
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(true);
            if !alive {
                let _ = sqlx::query(&format!("DROP DATABASE IF EXISTS {db} WITH (FORCE)"))
                    .execute(&admin.pool)
                    .await;
            }
        }
        sqlx::query(&format!("CREATE DATABASE {name}"))
            .execute(&admin.pool)
            .await?;
        admin.pool.close().await;
        let store = Store::connect(&swap_db(&admin_url, &name), 20).await?;
        store.migrate().await?;
        Ok(TestDb {
            store,
            name,
            admin_url,
        })
    }

    pub async fn cleanup(self) -> Result<()> {
        self.store.pool.close().await;
        let admin = Store::connect(&self.admin_url, 1).await?;
        sqlx::query(&format!(
            "DROP DATABASE IF EXISTS {} WITH (FORCE)",
            self.name
        ))
        .execute(&admin.pool)
        .await?;
        admin.pool.close().await;
        Ok(())
    }
}
