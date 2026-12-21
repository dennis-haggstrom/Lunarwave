//! A copy of the database every night (and once at start if none is from
//! today), kept for two weeks in <data>/backups. `VACUUM INTO` makes a
//! consistent copy while the server keeps running.

use std::path::PathBuf;
use std::time::Duration;

use serde::Serialize;

use crate::AppState;

const KEEP: usize = 14;

pub fn dir(s: &AppState) -> PathBuf {
    s.config.data_dir.join("backups")
}

#[derive(Serialize, Clone)]
pub struct BackupInfo {
    pub name: String,
    pub bytes: u64,
    /// Seconds since the epoch.
    pub made: u64,
}

/// The backups, newest first.
pub fn list(s: &AppState) -> Vec<BackupInfo> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir(s)) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if !(name.starts_with("palantiri-") && name.ends_with(".db")) {
                continue;
            }
            if let Ok(m) = e.metadata() {
                let made = m
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                out.push(BackupInfo {
                    name,
                    bytes: m.len(),
                    made,
                });
            }
        }
    }
    out.sort_by(|a, b| b.name.cmp(&a.name));
    out
}

fn today() -> String {
    let now = time::OffsetDateTime::now_utc();
    format!(
        "{:04}-{:02}-{:02}",
        now.year(),
        u8::from(now.month()),
        now.day()
    )
}

/// Makes today's backup (unless there is one) and drops the oldest.
pub async fn make(s: &AppState) -> anyhow::Result<Option<BackupInfo>> {
    let d = dir(s);
    tokio::fs::create_dir_all(&d).await?;
    let name = format!("palantiri-{}.db", today());
    let path = d.join(&name);
    if path.exists() {
        return Ok(None);
    }
    let tmp = d.join(format!("{name}.part"));
    let _ = tokio::fs::remove_file(&tmp).await;
    sqlx::query("VACUUM INTO ?")
        .bind(tmp.to_string_lossy().to_string())
        .execute(&s.db)
        .await?;
    tokio::fs::rename(&tmp, &path).await?;
    let all = list(s);
    for old in all.iter().skip(KEEP) {
        let _ = tokio::fs::remove_file(d.join(&old.name)).await;
    }
    Ok(list(s).into_iter().find(|b| b.name == name))
}

pub async fn run_forever(s: AppState) {
    tokio::time::sleep(Duration::from_secs(60)).await;
    loop {
        match make(&s).await {
            Ok(Some(b)) => {
                tracing::info!("database backup {} ({} bytes)", b.name, b.bytes);
                crate::activity::log(&s.db, "backup", format!("Database backed up ({}).", b.name)).await;
            }
            Ok(None) => {}
            Err(e) => crate::activity::alert(&s.db, "backup", format!("The nightly database backup failed: {e:#}")).await,
        }
        // Checked every hour; a new day means a new copy.
        tokio::time::sleep(Duration::from_secs(3600)).await;
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn day_name() {
        let d = super::today();
        assert_eq!(d.len(), 10);
        assert_eq!(&d[4..5], "-");
    }
}
