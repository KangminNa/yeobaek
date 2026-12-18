//! 글별 기록. 이벤트는 지우지도 고치지도 않는다(append-only).
//! 이 약속은 SQLite 트리거로 지킨다. 압축해도 원본 이벤트는 남는다.

use std::path::Path;

use rusqlite::{Connection, params};

pub use rusqlite::Error;
pub type Result<T> = rusqlite::Result<T>;

/// events.kind 값
pub mod kind {
    pub const EDIT: &str = "edit";
    pub const PARAGRAPH_DONE: &str = "paragraph_done";
    pub const TRIGGER: &str = "trigger";
    pub const CARD_ADDED: &str = "card_added";
    pub const ADOPTED: &str = "adopted";
    pub const FADED: &str = "faded";
    pub const ASK: &str = "ask";
    pub const ANSWER: &str = "answer";
    pub const BLOCKED: &str = "blocked";
    pub const COMPACTION: &str = "compaction";
}

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS events (
    id   INTEGER PRIMARY KEY,
    at   INTEGER NOT NULL,
    kind TEXT    NOT NULL,
    data TEXT    NOT NULL DEFAULT '{}'
);
CREATE TRIGGER IF NOT EXISTS events_no_update BEFORE UPDATE ON events
BEGIN SELECT RAISE(ABORT, 'events are append-only'); END;
CREATE TRIGGER IF NOT EXISTS events_no_delete BEFORE DELETE ON events
BEGIN SELECT RAISE(ABORT, 'events are append-only'); END;

CREATE TABLE IF NOT EXISTS cards (
    id             TEXT    PRIMARY KEY,
    kind           TEXT    NOT NULL,
    about          TEXT    NOT NULL,
    summary        TEXT    NOT NULL,
    sources        TEXT    NOT NULL DEFAULT '[]',
    keywords       TEXT    NOT NULL DEFAULT '[]',
    anchor_text    TEXT    NOT NULL DEFAULT '',
    status         TEXT    NOT NULL DEFAULT 'new',
    trigger_reason TEXT    NOT NULL DEFAULT '',
    created_at     INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS claims (
    sentence_hash TEXT PRIMARY KEY,
    sentence      TEXT NOT NULL,
    hesitation    REAL NOT NULL DEFAULT 0,
    centrality    REAL NOT NULL DEFAULT 0,
    critique      TEXT,
    survived      INTEGER,
    edited_after  INTEGER
);

-- 고정한 결정. 요약 대상이 아니다
CREATE TABLE IF NOT EXISTS pins (
    id   INTEGER PRIMARY KEY,
    at   INTEGER NOT NULL,
    text TEXT    NOT NULL
);

CREATE TABLE IF NOT EXISTS purpose_versions (
    version INTEGER PRIMARY KEY,
    at      INTEGER NOT NULL,
    raw     TEXT    NOT NULL
);

CREATE TABLE IF NOT EXISTS sessions (
    id             INTEGER PRIMARY KEY,
    started_at     INTEGER NOT NULL,
    ended_at       INTEGER,
    summary        TEXT,
    open_questions TEXT NOT NULL DEFAULT '[]',
    focus          TEXT NOT NULL DEFAULT '[]'
);

CREATE TABLE IF NOT EXISTS usage (
    day        TEXT    NOT NULL,
    brain      TEXT    NOT NULL,
    model      TEXT    NOT NULL,
    input      INTEGER NOT NULL DEFAULT 0,
    output     INTEGER NOT NULL DEFAULT 0,
    cache_read INTEGER NOT NULL DEFAULT 0,
    searches   INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (day, brain, model)
);
"#;

pub struct Store {
    conn: Connection,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self { conn })
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self { conn })
    }

    /// 이벤트를 하나 더한다. `data_json`은 JSON 문자열
    pub fn append_event(&self, at_ms: u64, kind: &str, data_json: &str) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO events (at, kind, data) VALUES (?1, ?2, ?3)",
            params![at_ms as i64, kind, data_json],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn event_count(&self, kind: &str) -> Result<i64> {
        self.conn.query_row(
            "SELECT COUNT(*) FROM events WHERE kind = ?1",
            params![kind],
            |r| r.get(0),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_are_recorded() {
        let s = Store::open_in_memory().unwrap();
        s.append_event(1, kind::TRIGGER, r#"{"weight":5.0}"#)
            .unwrap();
        s.append_event(2, kind::BLOCKED, "{}").unwrap();
        assert_eq!(s.event_count(kind::TRIGGER).unwrap(), 1);
        assert_eq!(s.event_count(kind::BLOCKED).unwrap(), 1);
    }

    #[test]
    fn events_cannot_be_changed_or_deleted() {
        let s = Store::open_in_memory().unwrap();
        s.append_event(1, kind::EDIT, "{}").unwrap();
        assert!(s.conn.execute("UPDATE events SET kind = 'x'", []).is_err());
        assert!(s.conn.execute("DELETE FROM events", []).is_err());
        assert_eq!(s.event_count(kind::EDIT).unwrap(), 1);
    }
}
