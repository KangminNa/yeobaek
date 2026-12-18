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
    pub const PASTE: &str = "paste";
    /// 문단 완성 외의 신호(썼다 지운 표현, 오래 멈춤)
    pub const SIGNAL: &str = "signal";
    pub const SAVE: &str = "save";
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

/// usage 표의 한 줄. `brain` 크레이트를 모르도록 숫자만 받는다
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UsageRow {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub searches: u64,
}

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

    /// 이벤트 여러 개를 한 트랜잭션으로 더한다. 키 입력처럼 잦은 기록용
    pub fn append_events<'a>(
        &self,
        events: impl IntoIterator<Item = (u64, &'a str, String)>,
    ) -> Result<usize> {
        let tx = self.conn.unchecked_transaction()?;
        let mut n = 0;
        {
            let mut stmt = tx.prepare("INSERT INTO events (at, kind, data) VALUES (?1, ?2, ?3)")?;
            for (at, kind, data) in events {
                stmt.execute(params![at as i64, kind, data])?;
                n += 1;
            }
        }
        tx.commit()?;
        Ok(n)
    }

    /// 사용량을 더한다. 같은 날·회사·모델이면 한 줄에 쌓는다
    pub fn add_usage(&self, day: &str, brain: &str, model: &str, u: &UsageRow) -> Result<()> {
        self.conn.execute(
            "INSERT INTO usage (day, brain, model, input, output, cache_read, searches)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT (day, brain, model) DO UPDATE SET
                 input      = input      + excluded.input,
                 output     = output     + excluded.output,
                 cache_read = cache_read + excluded.cache_read,
                 searches   = searches   + excluded.searches",
            params![
                day,
                brain,
                model,
                u.input as i64,
                u.output as i64,
                u.cache_read as i64,
                u.searches as i64
            ],
        )?;
        Ok(())
    }

    /// 그날의 사용량, 회사·모델별
    pub fn usage_on(&self, day: &str) -> Result<Vec<(String, String, UsageRow)>> {
        let mut stmt = self.conn.prepare(
            "SELECT brain, model, input, output, cache_read, searches
             FROM usage WHERE day = ?1 ORDER BY brain, model",
        )?;
        let rows = stmt.query_map(params![day], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                UsageRow {
                    input: r.get::<_, i64>(2)? as u64,
                    output: r.get::<_, i64>(3)? as u64,
                    cache_read: r.get::<_, i64>(4)? as u64,
                    searches: r.get::<_, i64>(5)? as u64,
                },
            ))
        })?;
        rows.collect()
    }

    /// 고정한 결정, 고정한 순서대로. 원문 그대로 두뇌에 들어간다
    pub fn pins(&self) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare("SELECT text FROM pins ORDER BY id")?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        rows.collect()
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
    fn batch_of_events_is_recorded_together() {
        let s = Store::open_in_memory().unwrap();
        let batch = vec![
            (1, kind::EDIT, "{}".to_string()),
            (2, kind::EDIT, "{}".to_string()),
            (3, kind::SIGNAL, "{}".to_string()),
        ];
        assert_eq!(s.append_events(batch).unwrap(), 3);
        assert_eq!(s.event_count(kind::EDIT).unwrap(), 2);
    }

    #[test]
    fn usage_adds_up_per_day_brain_model() {
        let s = Store::open_in_memory().unwrap();
        let one = UsageRow {
            input: 100,
            output: 20,
            cache_read: 0,
            searches: 1,
        };
        s.add_usage("2026-12-18", "anthropic", "claude-opus-5-5", &one)
            .unwrap();
        s.add_usage("2026-12-18", "anthropic", "claude-opus-5-5", &one)
            .unwrap();
        s.add_usage("2026-12-18", "mock", "echo", &one).unwrap();
        s.add_usage("2026-12-19", "anthropic", "claude-opus-5-5", &one)
            .unwrap();
        let day = s.usage_on("2026-12-18").unwrap();
        assert_eq!(day.len(), 2);
        assert_eq!(day[0].0, "anthropic");
        assert_eq!(day[0].2.input, 200);
        assert_eq!(day[0].2.searches, 2);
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
