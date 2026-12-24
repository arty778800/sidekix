//! Phase B5: Embedded SQLite + WAL store with FTS5 full-text search, non-destructive
//! `history.json` migration, and crash/boot recovery.
//!
//! Stored alongside `history.json` and `settings.json` at `<app_config_dir>/sidekix.db`.
//! Existing `history.json` is NEVER modified or deleted.

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Manager};

pub const CURRENT_SCHEMA_VERSION: i64 = 4;

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BootStats {
    pub migrated_messages: usize,
    pub recovered_interrupted: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DbStatus {
    pub path: String,
    pub schema_version: i64,
    pub wal_mode: bool,
    pub thread_count: i64,
    pub message_count: i64,
    pub approval_count: i64,
    pub usage_count: i64,
    pub memory_count: i64,
    pub migrated_messages: usize,
    pub recovered_interrupted: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub id: String,
    pub thread_id: String,
    pub companion_id: Option<String>,
    pub role: String,
    pub snippet: String,
    pub content: String,
    pub created_at: i64,
    pub rank: f64,
}

struct DbHandle {
    path: PathBuf,
    conn: Mutex<Connection>,
    boot: BootStats,
}

static DB: OnceLock<DbHandle> = OnceLock::new();

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Open (or create) the SQLite database at `db_path`, apply WAL + migrations, optionally migrate
/// an existing `history.json` non-destructively when `messages` is empty, and run boot recovery.
pub fn open_and_init(db_path: &Path, history_json_path: Option<&Path>) -> Result<(Connection, BootStats), String> {
    if let Some(parent) = db_path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Could not create database folder: {e}"))?;
    }
    let mut conn = Connection::open(db_path)
        .map_err(|e| format!("Could not open sidekix.db: {e}"))?;

    // Set pragmas: WAL mode, NORMAL sync, foreign keys, busy timeout.
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA foreign_keys = ON;
         PRAGMA busy_timeout = 5000;",
    )
    .map_err(|e| format!("Could not configure SQLite pragmas: {e}"))?;

    apply_migrations(&mut conn)?;

    let mut boot = BootStats::default();

    // Non-destructive one-time import of existing history.json if messages table is empty.
    if let Some(hpath) = history_json_path {
        if hpath.exists() {
            let count: i64 = conn
                .query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0))
                .unwrap_or(0);
            if count == 0 {
                boot.migrated_messages = import_history_json(&mut conn, hpath).unwrap_or_else(|e| {
                    eprintln!("sidekix db: history.json import skipped: {e}");
                    0
                });
            }
        }
    }

    // Boot recovery: mark any stale in-flight turns as interrupted.
    boot.recovered_interrupted = recover_running_messages(&conn)?;

    Ok((conn, boot))
}

fn apply_migrations(conn: &mut Connection) -> Result<(), String> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_version (
            version INTEGER PRIMARY KEY,
            applied_at INTEGER NOT NULL
        );",
    )
    .map_err(|e| format!("Could not create schema_version table: {e}"))?;

    let current: i64 = conn
        .query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_version",
            [],
            |r| r.get(0),
        )
        .unwrap_or(0);

    if current < 1 {
        let tx = conn
            .transaction()
            .map_err(|e| format!("Could not start migration v1 transaction: {e}"))?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS threads (
                id TEXT PRIMARY KEY,
                companion_id TEXT,
                title TEXT,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS messages (
                id TEXT PRIMARY KEY,
                thread_id TEXT NOT NULL,
                companion_id TEXT,
                role TEXT NOT NULL,
                content TEXT NOT NULL,
                status TEXT NOT NULL DEFAULT 'done',
                created_at INTEGER NOT NULL,
                FOREIGN KEY (thread_id) REFERENCES threads(id) ON DELETE CASCADE
            );

            CREATE INDEX IF NOT EXISTS idx_messages_thread_created
                ON messages(thread_id, created_at);

            CREATE VIRTUAL TABLE IF NOT EXISTS messages_fts USING fts5(
                content,
                content='messages',
                content_rowid='rowid'
            );

            CREATE TRIGGER IF NOT EXISTS messages_ai AFTER INSERT ON messages BEGIN
                INSERT INTO messages_fts(rowid, content) VALUES (new.rowid, new.content);
            END;

            CREATE TRIGGER IF NOT EXISTS messages_ad AFTER DELETE ON messages BEGIN
                INSERT INTO messages_fts(messages_fts, rowid, content) VALUES ('delete', old.rowid, old.content);
            END;

            CREATE TRIGGER IF NOT EXISTS messages_au AFTER UPDATE ON messages BEGIN
                INSERT INTO messages_fts(messages_fts, rowid, content) VALUES ('delete', old.rowid, old.content);
                INSERT INTO messages_fts(rowid, content) VALUES (new.rowid, new.content);
            END;

            CREATE TABLE IF NOT EXISTS usage_ledger (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                provider TEXT,
                model TEXT,
                companion_id TEXT,
                input_tokens INTEGER,
                output_tokens INTEGER,
                created_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS approvals_audit (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                companion_id TEXT,
                action TEXT,
                decision TEXT,
                summary TEXT,
                created_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS memories (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                scope TEXT NOT NULL,
                companion_id TEXT,
                tier TEXT NOT NULL,
                key TEXT NOT NULL,
                value TEXT NOT NULL,
                updated_at INTEGER NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_memories_scope_tier_key
                ON memories(scope, tier, key);",
        )
        .map_err(|e| format!("Migration v1 failed: {e}"))?;

        tx.execute(
            "INSERT OR IGNORE INTO schema_version(version, applied_at) VALUES (?1, ?2)",
            params![1i64, now_ms()],
        )
        .map_err(|e| format!("Could not record schema_version v1: {e}"))?;

        tx.commit()
            .map_err(|e| format!("Could not commit migration v1: {e}"))?;
    }

    if current < 2 {
        crate::instant_actions::ensure_tables(conn)?;
        conn.execute(
            "INSERT OR IGNORE INTO schema_version(version, applied_at) VALUES (?1, ?2)",
            params![2i64, now_ms()],
        )
        .map_err(|e| format!("Could not record schema_version v2: {e}"))?;
    }

    if current < 3 {
        crate::instant_actions::ensure_recipe_pack_tables(conn)?;
        conn.execute(
            "INSERT OR IGNORE INTO schema_version(version, applied_at) VALUES (?1, ?2)",
            params![3i64, now_ms()],
        )
        .map_err(|e| format!("Could not record schema_version v3: {e}"))?;
    }

    if current < 4 {
        crate::instant_actions::ensure_recipe_pack_tables(conn)?;
        crate::instant_actions::ensure_recipe_pack_v4_columns(conn)?;
        conn.execute(
            "INSERT OR IGNORE INTO schema_version(version, applied_at) VALUES (?1, ?2)",
            params![4i64, now_ms()],
        )
        .map_err(|e| format!("Could not record schema_version v4: {e}"))?;
    }

    Ok(())
}

/// Non-destructive import of `history.json` (supports both `StoredTabs` and legacy `Vec<StoredTurn>`).
fn import_history_json(conn: &mut Connection, history_path: &Path) -> Result<usize, String> {
    let raw = std::fs::read_to_string(history_path)
        .map_err(|e| format!("Could not read history.json: {e}"))?;
    if raw.trim().is_empty() {
        return Ok(0);
    }

    let tabs: Vec<(String, Vec<crate::history::StoredTurn>)> =
        if let Ok(stored_tabs) = serde_json::from_str::<crate::history::StoredTabs>(&raw) {
            stored_tabs
                .tabs
                .into_iter()
                .map(|t| (t.id, t.messages))
                .collect()
        } else if let Ok(turns) = serde_json::from_str::<Vec<crate::history::StoredTurn>>(&raw) {
            if turns.is_empty() {
                Vec::new()
            } else {
                vec![("default".to_string(), turns)]
            }
        } else {
            return Ok(0);
        };

    let base_ts = now_ms();
    let tx = conn
        .transaction()
        .map_err(|e| format!("Could not start history import transaction: {e}"))?;

    let mut imported = 0usize;
    for (tab_idx, (tab_id, messages)) in tabs.into_iter().enumerate() {
        let tid = if tab_id.trim().is_empty() {
            format!("tab-{}", tab_idx + 1)
        } else {
            tab_id
        };
        let title = messages
            .iter()
            .find(|m| m.role == "user" && !m.content.trim().is_empty())
            .map(|m| {
                let redacted = crate::redact::redact_str(m.content.trim());
                redacted.chars().take(64).collect::<String>()
            });
        tx.execute(
            "INSERT OR IGNORE INTO threads(id, companion_id, title, created_at, updated_at)
             VALUES (?1, NULL, ?2, ?3, ?3)",
            params![tid, title, base_ts],
        )
        .map_err(|e| format!("Could not insert migrated thread: {e}"))?;

        for (msg_idx, turn) in messages.into_iter().enumerate() {
            if turn.role != "user" && turn.role != "assistant" {
                continue;
            }
            let content = crate::redact::redact_str(&turn.content);
            if content.trim().is_empty() {
                continue;
            }
            let msg_id = format!("migrated-{tid}-{msg_idx}");
            let ts = base_ts + msg_idx as i64;
            tx.execute(
                "INSERT OR IGNORE INTO messages(id, thread_id, companion_id, role, content, status, created_at)
                 VALUES (?1, ?2, NULL, ?3, ?4, 'done', ?5)",
                params![msg_id, tid, turn.role, content, ts],
            )
            .map_err(|e| format!("Could not insert migrated message: {e}"))?;
            imported += 1;
        }
    }

    tx.commit()
        .map_err(|e| format!("Could not commit history import: {e}"))?;
    Ok(imported)
}

fn recover_running_messages(conn: &Connection) -> Result<usize, String> {
    let changed = conn
        .execute(
            "UPDATE messages SET status = 'interrupted' WHERE status = 'running'",
            [],
        )
        .map_err(|e| format!("Boot recovery query failed: {e}"))?;
    Ok(changed)
}

/// Initialize the global SQLite store during Tauri `setup`.
pub fn init(app: &AppHandle) {
    let Ok(dir) = app.path().app_config_dir() else {
        eprintln!("sidekix db: could not resolve app_config_dir");
        return;
    };
    let db_path = dir.join("sidekix.db");
    let history_path = dir.join("history.json");
    match open_and_init(&db_path, Some(&history_path)) {
        Ok((conn, boot)) => {
            eprintln!(
                "sidekix db: ready at {} (migrated={}, recovered_interrupted={})",
                db_path.display(),
                boot.migrated_messages,
                boot.recovered_interrupted
            );
            let _ = DB.set(DbHandle {
                path: db_path,
                conn: Mutex::new(conn),
                boot,
            });
            crate::instant_actions::seed_defaults_if_needed();
        }
        Err(err) => {
            eprintln!("sidekix db: init failed: {err}");
        }
    }
}

/// Record the start of a chat turn: inserts the user message (`done`) and a placeholder assistant
/// message (`running`). Returns the generated assistant message ID so `record_turn_finish` can
/// update it when the stream completes.
pub fn record_turn_start(
    thread_id: &str,
    companion_id: Option<&str>,
    user_text: &str,
    request_id: u32,
) -> Option<String> {
    let handle = DB.get()?;
    let conn = handle.conn.lock().ok()?;
    let ts = now_ms();
    let tid = if thread_id.trim().is_empty() { "default" } else { thread_id };
    let redacted_user = crate::redact::redact_str(user_text);
    let title: String = redacted_user.trim().chars().take(64).collect();
    let _ = conn.execute(
        "INSERT INTO threads(id, companion_id, title, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?4)
         ON CONFLICT(id) DO UPDATE SET updated_at = excluded.updated_at",
        params![tid, companion_id, if title.is_empty() { None } else { Some(title) }, ts],
    );
    let user_msg_id = format!("u-{request_id}-{ts}");
    let assistant_msg_id = format!("a-{request_id}-{ts}");
    if !redacted_user.trim().is_empty() {
        let _ = conn.execute(
            "INSERT OR IGNORE INTO messages(id, thread_id, companion_id, role, content, status, created_at)
             VALUES (?1, ?2, ?3, 'user', ?4, 'done', ?5)",
            params![user_msg_id, tid, companion_id, redacted_user, ts],
        );
    }
    let _ = conn.execute(
        "INSERT OR IGNORE INTO messages(id, thread_id, companion_id, role, content, status, created_at)
         VALUES (?1, ?2, ?3, 'assistant', '', 'running', ?4)",
        params![assistant_msg_id, tid, companion_id, ts + 1],
    );
    Some(assistant_msg_id)
}

/// Complete an in-flight assistant turn (`status`: `"done"`, `"error"`, or `"interrupted"`).
pub fn record_turn_finish(assistant_msg_id: &str, assistant_text: &str, status: &str) {
    let Some(handle) = DB.get() else { return };
    let Ok(conn) = handle.conn.lock() else { return };
    let redacted = crate::redact::redact_str(assistant_text);
    let ts = now_ms();
    let _ = conn.execute(
        "UPDATE messages SET content = ?1, status = ?2 WHERE id = ?3",
        params![redacted, status, assistant_msg_id],
    );
    let _ = conn.execute(
        "UPDATE threads SET updated_at = ?1 WHERE id = (SELECT thread_id FROM messages WHERE id = ?2)",
        params![ts, assistant_msg_id],
    );
}

/// Record a permission approval decision (read-only audit; summary is always secret-redacted).
pub fn record_approval(
    companion_id: Option<&str>,
    action: &str,
    decision: &str,
    summary: &str,
) {
    let Some(handle) = DB.get() else { return };
    let Ok(conn) = handle.conn.lock() else { return };
    let _ = record_approval_conn(&conn, companion_id, action, decision, summary);
}

fn record_approval_conn(
    conn: &Connection,
    companion_id: Option<&str>,
    action: &str,
    decision: &str,
    summary: &str,
) -> Result<(), String> {
    let redacted_summary = crate::redact::redact_str(summary);
    conn.execute(
        "INSERT INTO approvals_audit(companion_id, action, decision, summary, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![companion_id, action, decision, redacted_summary, now_ms()],
    )
    .map_err(|e| format!("Could not record approval audit: {e}"))?;
    Ok(())
}

/// Record genuine token usage when reported by a provider. Never called with fabricated numbers.
#[allow(dead_code)]
pub fn record_usage(
    provider: &str,
    model: &str,
    companion_id: Option<&str>,
    input_tokens: i64,
    output_tokens: i64,
) {
    let Some(handle) = DB.get() else { return };
    let Ok(conn) = handle.conn.lock() else { return };
    let _ = record_usage_conn(&conn, provider, model, companion_id, input_tokens, output_tokens);
}

fn record_usage_conn(
    conn: &Connection,
    provider: &str,
    model: &str,
    companion_id: Option<&str>,
    input_tokens: i64,
    output_tokens: i64,
) -> Result<(), String> {
    conn.execute(
        "INSERT INTO usage_ledger(provider, model, companion_id, input_tokens, output_tokens, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![provider, model, companion_id, input_tokens, output_tokens, now_ms()],
    )
    .map_err(|e| format!("Could not record usage: {e}"))?;
    Ok(())
}

/// Sanitize arbitrary user search input into a safe FTS5 MATCH expression so punctuation,
/// unmatched quotes, colons, dashes, or boolean operators can never cause a SQLite syntax error.
pub fn sanitize_fts_query(raw: &str) -> Option<String> {
    let tokens: Vec<String> = raw
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|t| !t.is_empty())
        .take(12)
        .map(|t| format!("\"{}\"*", t.replace('"', "")))
        .collect();
    if tokens.is_empty() {
        None
    } else {
        Some(tokens.join(" "))
    }
}

fn search_messages_conn(conn: &Connection, query: &str, limit: usize) -> Result<Vec<SearchHit>, String> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let limit = limit.clamp(1, 50) as i64;
    let Some(fts_expr) = sanitize_fts_query(trimmed) else {
        return Ok(Vec::new());
    };

    let mut stmt = conn
        .prepare(
            "SELECT m.id, m.thread_id, m.companion_id, m.role,
                    snippet(messages_fts, 0, '[', ']', '...', 18) AS snip,
                    m.content, m.created_at, bm25(messages_fts) AS rank
             FROM messages_fts
             JOIN messages m ON m.rowid = messages_fts.rowid
             WHERE messages_fts MATCH ?1 AND m.content != ''
             ORDER BY rank ASC, m.created_at DESC
             LIMIT ?2",
        )
        .map_err(|e| format!("Could not prepare FTS5 search: {e}"))?;

    let rows = stmt
        .query_map(params![fts_expr, limit], |row| {
            Ok(SearchHit {
                id: row.get(0)?,
                thread_id: row.get(1)?,
                companion_id: row.get(2)?,
                role: row.get(3)?,
                snippet: row.get(4)?,
                content: row.get(5)?,
                created_at: row.get(6)?,
                rank: row.get(7)?,
            })
        })
        .map_err(|e| format!("FTS5 search failed: {e}"))?;

    let mut hits = Vec::new();
    for row in rows {
        if let Ok(hit) = row {
            hits.push(hit);
        }
    }
    Ok(hits)
}

fn status_from_conn(conn: &Connection, path: &Path, boot: &BootStats) -> Result<DbStatus, String> {
    let journal_mode: String = conn
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .unwrap_or_default();
    let schema_version: i64 = conn
        .query_row("SELECT COALESCE(MAX(version), 0) FROM schema_version", [], |r| r.get(0))
        .unwrap_or(0);
    let count = |table: &str| -> i64 {
        conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .optional()
            .ok()
            .flatten()
            .unwrap_or(0)
    };
    Ok(DbStatus {
        path: path.display().to_string(),
        schema_version,
        wal_mode: journal_mode.eq_ignore_ascii_case("wal"),
        thread_count: count("threads"),
        message_count: count("messages"),
        approval_count: count("approvals_audit"),
        usage_count: count("usage_ledger"),
        memory_count: count("memories"),
        migrated_messages: boot.migrated_messages,
        recovered_interrupted: boot.recovered_interrupted,
    })
}


/// Run a closure with a locked reference to the shared `sidekix.db` SQLite connection.
pub fn with_conn<T, F: FnOnce(&Connection) -> Result<T, String>>(f: F) -> Result<T, String> {
    let handle = DB
        .get()
        .ok_or_else(|| "Database is not initialized.".to_string())?;
    let conn = handle
        .conn
        .lock()
        .map_err(|_| "Database lock poisoned.".to_string())?;
    f(&conn)
}

#[tauri::command]
pub fn db_status() -> Result<DbStatus, String> {
    let handle = DB.get().ok_or_else(|| "Database is not initialized.".to_string())?;
    let conn = handle
        .conn
        .lock()
        .map_err(|_| "Database lock poisoned.".to_string())?;
    status_from_conn(&conn, &handle.path, &handle.boot)
}

#[tauri::command]
pub fn search_messages(query: String, limit: Option<usize>) -> Result<Vec<SearchHit>, String> {
    let handle = DB.get().ok_or_else(|| "Database is not initialized.".to_string())?;
    let conn = handle
        .conn
        .lock()
        .map_err(|_| "Database lock poisoned.".to_string())?;
    search_messages_conn(&conn, &query, limit.unwrap_or(10))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(1);

    fn temp_dir(name: &str) -> PathBuf {
        let n = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "sidekix-db-test-{name}-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp test dir");
        dir
    }

    #[test]
    fn migration_is_idempotent() {
        let dir = temp_dir("idempotent");
        let db_path = dir.join("sidekix.db");
        let (mut conn, _) = open_and_init(&db_path, None).expect("first init");
        apply_migrations(&mut conn).expect("second migration run");
        let status = status_from_conn(&conn, &db_path, &BootStats::default()).expect("status");
        assert_eq!(status.schema_version, CURRENT_SCHEMA_VERSION);
        assert!(status.wal_mode);
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn imports_history_json_without_modifying_source() {
        let dir = temp_dir("history-import");
        let db_path = dir.join("sidekix.db");
        let history_path = dir.join("history.json");
        let original = r#"{
          "tabs": [
            {
              "id": "tab-1",
              "messages": [
                { "role": "user", "content": "Hello Sidekix dynamic island" },
                { "role": "assistant", "content": "Ready around the notch!" }
              ]
            }
          ],
          "active": "tab-1"
        }"#;
        std::fs::write(&history_path, original).expect("write history.json");

        let (conn, boot) = open_and_init(&db_path, Some(&history_path)).expect("init with history");
        assert_eq!(boot.migrated_messages, 2);
        // Source file must remain untouched.
        let after = std::fs::read_to_string(&history_path).expect("read history.json");
        assert_eq!(after, original);

        // Re-opening must not duplicate migrated messages.
        drop(conn);
        let (conn2, boot2) = open_and_init(&db_path, Some(&history_path)).expect("reopen");
        assert_eq!(boot2.migrated_messages, 0);
        let status = status_from_conn(&conn2, &db_path, &boot2).expect("status");
        assert_eq!(status.message_count, 2);
        assert_eq!(status.thread_count, 1);

        drop(conn2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn boot_recovery_marks_running_as_interrupted() {
        let dir = temp_dir("boot-recovery");
        let db_path = dir.join("sidekix.db");
        let (conn, _) = open_and_init(&db_path, None).expect("init");
        conn.execute(
            "INSERT INTO threads(id, companion_id, title, created_at, updated_at) VALUES ('t1', NULL, 'Test', 1, 1)",
            [],
        )
        .expect("insert thread");
        conn.execute(
            "INSERT INTO messages(id, thread_id, companion_id, role, content, status, created_at) VALUES ('m1', 't1', NULL, 'assistant', 'partial', 'running', 2)",
            [],
        )
        .expect("insert running msg");
        drop(conn);

        let (conn2, boot) = open_and_init(&db_path, None).expect("reopen for recovery");
        assert_eq!(boot.recovered_interrupted, 1);
        let status: String = conn2
            .query_row("SELECT status FROM messages WHERE id = 'm1'", [], |r| r.get(0))
            .expect("read status");
        assert_eq!(status, "interrupted");

        drop(conn2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fts5_search_finds_matches_and_handles_special_chars() {
        let dir = temp_dir("fts5");
        let db_path = dir.join("sidekix.db");
        let (conn, _) = open_and_init(&db_path, None).expect("init");
        conn.execute(
            "INSERT INTO threads(id, companion_id, title, created_at, updated_at) VALUES ('t1', NULL, 'Search', 1, 1)",
            [],
        )
        .expect("insert thread");
        conn.execute(
            "INSERT INTO messages(id, thread_id, companion_id, role, content, status, created_at) VALUES ('m1', 't1', NULL, 'assistant', 'SQLite WAL mode with FTS5 full-text search is fast.', 'done', 2)",
            [],
        )
        .expect("insert msg");

        let hits = search_messages_conn(&conn, "SQLite FTS5", 5).expect("fts search");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, "m1");

        // Special characters / unmatched quotes / operators must never error.
        let weird = search_messages_conn(&conn, r#"("SQLite": -FTS5* ^search)!!!"#, 5).expect("special char search");
        assert_eq!(weird.len(), 1);
        let ops = search_messages_conn(&conn, r#"("SQLite": -OR* ^NOT)!!!"#, 5).expect("boolean operator input must not error");
        assert!(ops.is_empty());
        let empty = search_messages_conn(&conn, r#"*** "" --- :::"#, 5).expect("punctuation only");
        assert!(empty.is_empty());

        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn approval_audit_redacts_secrets_and_logs_usage() {
        let dir = temp_dir("audit-usage");
        let db_path = dir.join("sidekix.db");
        let (conn, _) = open_and_init(&db_path, None).expect("init");

        record_approval_conn(
            &conn,
            Some("main"),
            "run_shell",
            "allow",
            "curl -H 'Authorization: Bearer xai-1234567890abcdefghijklmnop' https://api.x.ai",
        )
        .expect("record approval");

        let summary: String = conn
            .query_row("SELECT summary FROM approvals_audit LIMIT 1", [], |r| r.get(0))
            .expect("read summary");
        assert!(!summary.contains("xai-1234567890abcdefghijklmnop"));

        record_usage_conn(&conn, "api_key", "grok-4", Some("main"), 1200, 350).expect("record usage");
        let status = status_from_conn(&conn, &db_path, &BootStats::default()).expect("status");
        assert_eq!(status.approval_count, 1);
        assert_eq!(status.usage_count, 1);

        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
