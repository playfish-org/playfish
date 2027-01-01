// crates/blofish-server/src/changes.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Library change log reader that lets other apps sync with the library.

//! The library change log (migrations/0020_library_changes.sql): triggers record the latest
//! change of every title, episode, track, library and root folder, numbered in order. Other
//! apps (Playfish) read it through GET /api/sync and GET /api/events to stay in step.

use libfish_model::{LibraryChange, SyncPage};
use sqlx::SqlitePool;

/// Changes sent in one page.
const PAGE: i64 = 1000;
/// How long deletions are remembered. A client away longer than this starts over.
const KEEP_DELETED_DAYS: i64 = 30;

/// The latest change number, and the number below which changes may have been forgotten.
pub async fn position(db: &SqlitePool) -> sqlx::Result<(i64, i64)> {
    sqlx::query_as("SELECT n, pruned FROM library_change_seq WHERE id = 1").fetch_one(db).await
}

/// Changes after `since`, oldest first, at most one page.
pub async fn after(db: &SqlitePool, since: i64) -> sqlx::Result<Vec<LibraryChange>> {
    sqlx::query_as(
        "SELECT seq, entity, entity_id, parent_id, deleted, changed_at FROM library_changes
         WHERE seq > ? ORDER BY seq LIMIT ?",
    )
    .bind(since)
    .bind(PAGE)
    .fetch_all(db)
    .await
}

/// Whether a client last in step at `since` can catch up from the log.
pub fn can_resume(since: i64, latest: i64, pruned: i64) -> bool {
    since > 0 && since >= pruned && since <= latest
}

pub async fn sync(db: &SqlitePool, since: Option<i64>) -> sqlx::Result<SyncPage> {
    let (latest, pruned) = position(db).await?;
    let since = since.unwrap_or(0);
    if !can_resume(since, latest, pruned) {
        return Ok(SyncPage { seq: latest, reset: true, changes: vec![], more: false });
    }
    let changes = after(db, since).await?;
    let more = changes.len() as i64 == PAGE;
    let seq = if more { changes.last().map_or(latest, |c| c.seq) } else { latest };
    Ok(SyncPage { seq, reset: false, changes, more })
}

/// Forgets deletions older than a month (the task "Forget old library changes").
pub async fn prune(db: &SqlitePool) -> anyhow::Result<String> {
    let cutoff = (chrono::Utc::now() - chrono::Duration::days(KEEP_DELETED_DAYS)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let mut tx = db.begin().await?;
    let top: Option<i64> =
        sqlx::query_scalar("SELECT MAX(seq) FROM library_changes WHERE deleted = 1 AND changed_at < ?").bind(&cutoff).fetch_one(&mut *tx).await?;
    let Some(top) = top else { return Ok("nothing to forget".into()) };
    let gone = sqlx::query("DELETE FROM library_changes WHERE deleted = 1 AND changed_at < ?").bind(&cutoff).execute(&mut *tx).await?.rows_affected();
    sqlx::query("UPDATE library_change_seq SET pruned = MAX(pruned, ?) WHERE id = 1").bind(top).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(format!("forgot {gone} deleted items"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use libfish_model::ChangeEntity;

    #[test]
    fn resume() {
        assert!(!can_resume(0, 10, 0), "a new client starts over");
        assert!(can_resume(5, 10, 0));
        assert!(can_resume(10, 10, 0), "in step");
        assert!(!can_resume(3, 10, 4), "behind what was forgotten");
        assert!(!can_resume(11, 10, 0), "ahead: the database was replaced");
    }

    #[tokio::test]
    async fn log() {
        let db = crate::db::test_pool().await;
        let id: i64 =
            sqlx::query_scalar("INSERT INTO root_folders (path, media_type, library_id) VALUES ('/m', 'movie', 1) RETURNING id").fetch_one(&db).await.unwrap();
        let start = sync(&db, None).await.unwrap();
        assert!(start.reset);

        sqlx::query("UPDATE root_folders SET path = path WHERE id = ?").bind(id).execute(&db).await.unwrap();
        assert!(sync(&db, Some(start.seq)).await.unwrap().changes.is_empty(), "no real change");

        sqlx::query("UPDATE root_folders SET path = '/movies' WHERE id = ?").bind(id).execute(&db).await.unwrap();
        sqlx::query("DELETE FROM root_folders WHERE id = ?").bind(id).execute(&db).await.unwrap();
        let page = sync(&db, Some(start.seq)).await.unwrap();
        assert_eq!(page.changes.len(), 1, "one entry per item");
        let c = &page.changes[0];
        assert_eq!((c.entity, c.id, c.deleted, c.parent_id), (ChangeEntity::RootFolder, id, true, Some(1)));
        assert_eq!(page.seq, c.seq);
        assert!(sync(&db, Some(page.seq)).await.unwrap().changes.is_empty());
    }
}
