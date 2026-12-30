//! 글별 기록. 이벤트는 지우지도 고치지도 않는다(append-only).
//! 이 약속은 SQLite 트리거로 지킨다. 압축해도 원본 이벤트는 남는다.

use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};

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
    /// 여기서부터 이 글 위에 편집이 쌓인다: 글을 열 때와 사본을 화면에 다시 맞출 때. 해시와, 저장한 글과 다르면 글
    pub const BASE: &str = "base";
    /// 저장하지 못하고 꺼진 글을 기록에서 되살려 둠(글, 작성 출처)
    pub const LOST: &str = "lost";
    /// 되살리거나 그대로 두기로 함. `lost`에 그 이벤트 번호
    pub const LOST_DONE: &str = "lost_done";
    /// 차면 보내기가 실패함(연결, 한도, 형식 등). 이유와 호출 기준을 남긴다
    pub const COLLECT_FAILED: &str = "collect_failed";
    /// 써줘 요청(무엇을, 어떤 맥락 항목으로). 이 이벤트 번호가 요청 번호다
    pub const MAKE: &str = "make";
    /// 써줘 답(미리보기 글) 또는 실패. `make`에 요청 번호
    pub const MADE: &str = "made";
    /// 미리보기를 넣음
    pub const AI_INSERT: &str = "ai_insert";
    /// 선택한 글을 미리보기로 바꿈
    pub const AI_REPLACE: &str = "ai_replace";
    /// AI 구간을 고쳐 써서 사람 구간이 됨
    pub const AI_REWRITTEN: &str = "ai_rewritten";
    /// AI로 표시된 편집인데 미리보기와 글이 달라 출처를 모름으로 둠
    pub const AI_UNVERIFIED: &str = "ai_unverified";
    /// 검토(반박) 요청: 고른 주장과 그 점수(망설임, 중심성). 이 이벤트 번호가 요청 번호다
    pub const REVIEW: &str = "review";
    /// 검토 답 또는 실패. `review`에 요청 번호
    pub const REVIEWED: &str = "reviewed";
    /// 곧 다룰 주제를 예측함(번호, 주제, 낱말)
    pub const PREDICTED: &str = "predicted";
    /// 예측이 맞음: 그 주제를 쓰기 시작함
    pub const PREDICTION_HIT: &str = "prediction_hit";
    /// 예측이 빗나감: 새 문단이 여럿 지나도록 그 주제가 나오지 않음
    pub const PREDICTION_MISSED: &str = "prediction_missed";
    /// 블록 요청(만들기, 고치기). 요청 글과 맥락 항목 이름
    pub const BLOCK: &str = "block";
    /// 블록 새 버전. 버린 행과 그 까닭도
    pub const BLOCK_MADE: &str = "block_made";
    /// 블록을 만들지 않음(근거 모자람) 또는 실패
    pub const BLOCK_DECLINED: &str = "block_declined";
    /// 지금 버전을 바꿈(되돌리기)
    pub const BLOCK_VERSION: &str = "block_version";
    /// 블록 표시 줄을 본문에 넣음
    pub const BLOCK_INSERT: &str = "block_insert";
    /// 글만 읽기 요청: 보낸 본문의 해시와 글자 수(본문은 편집 이벤트에 이미 있다). 이 이벤트 번호가 요청 번호다
    pub const READ: &str = "read";
    /// 글만 읽기 답(거른 읽기, 걸러 낸 글) 또는 실패(오류 종류 이름). `read`에 요청 번호
    pub const READ_DONE: &str = "read_done";
    /// 쓸거리 추천을 부름(저절로인지, 재료 수)
    pub const SUGGEST: &str = "suggest";
    /// 추천 답(확인을 지난 것, 버린 것). `suggest`에 요청 번호
    pub const SUGGESTED: &str = "suggested";
    /// 추천 하나의 글을 다시 쓴 답. `suggest`에 요청 번호, `event`·`index`에 그 추천(`suggested` 번호와 차례)
    pub const SUGGEST_TEXT: &str = "suggest_text";
    /// 추천이나 다시 쓰기의 실패(오류 종류 이름). `suggest`에 요청 번호
    pub const SUGGEST_FAILED: &str = "suggest_failed";
    /// 추천을 치움(`suggested` 번호와 차례). `back`이면 치운 것을 되돌림
    pub const SUGGEST_OFF: &str = "suggest_off";
    /// 같이 쓰기를 부름(재료 수)
    pub const BESIDE: &str = "beside";
    /// AI가 옆 칸에 쓴 한 문단(확인을 지난 것). `beside`에 요청 번호
    pub const BESIDE_TEXT: &str = "beside_text";
    /// 같이 쓰기의 실패(까닭). `beside`에 요청 번호
    pub const BESIDE_FAILED: &str = "beside_failed";
    /// 새로 쓰기: 이 앞의 문단은 보이지도 보내지도 않는다
    pub const BESIDE_CLEAR: &str = "beside_clear";
    /// 카드를 치웠거나 되돌렸다
    pub const CARD_OFF: &str = "card_off";
    /// 변환해 파일로 저장함(형식, 문장 수, 폴더)
    pub const CONVERTED: &str = "converted";
    /// 발행을 눌렀다(저장소, 그 글의 번호, 소개, 확인 도장). 올리기 전에 남긴다: 올라갔는지는 저장소의 목록이 안다
    pub const PUBLISHED: &str = "published";
    /// 두뇌를 한 번 불러 든 양: 쓰임, 저절로인지, 실패인지, 회사, 모델, 토큰([`super::Spent`])
    pub const SPENT: &str = "spent";
}

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS events (
    id   INTEGER PRIMARY KEY,
    at   INTEGER NOT NULL,
    kind TEXT    NOT NULL,
    data TEXT    NOT NULL DEFAULT '{}'
);
CREATE INDEX IF NOT EXISTS events_kind ON events (kind);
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

-- 작성 출처(내부용). 저장할 때마다 통째로 바꾼다(이벤트가 아니라 지금 본문의 지도다).
-- 요청, 맥락, 모델은 make·made 이벤트에 있고 여기서는 요청 번호(make)로 잇는다
CREATE TABLE IF NOT EXISTS spans (
    start  INTEGER NOT NULL,
    "end"  INTEGER NOT NULL,
    origin TEXT    NOT NULL CHECK (origin IN ('human','ai_write','ai_edit','paste','unknown')),
    make   INTEGER
);

-- spans가 가리키는 본문(저장한 그대로)과 해시. 앱 밖에서 고쳐졌으면 이것과 비교해 다시 맞춘다
CREATE TABLE IF NOT EXISTS span_doc (
    id   INTEGER PRIMARY KEY CHECK (id = 1),
    at   INTEGER NOT NULL,
    hash TEXT    NOT NULL,
    text TEXT    NOT NULL
);

-- 하루 한도를 세는 표(auto-usage.db). 글의 기록에서는 이벤트(spent)에 남기기 전 판이 적은 것이다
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

-- 자료원을 부른 횟수(날마다)와 마지막 결과. 검색어는 남기지 않는다
CREATE TABLE IF NOT EXISTS source_calls (
    source   TEXT    NOT NULL,
    day      TEXT    NOT NULL,
    searches INTEGER NOT NULL DEFAULT 0,
    lookups  INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (source, day)
);
CREATE TABLE IF NOT EXISTS source_last (
    source TEXT PRIMARY KEY,
    at     INTEGER NOT NULL,
    error  TEXT
);

-- 계속 가져오는 자료원(sources.db에서만 쓴다). started는 기준으로 삼을 첫 목록을 받았는가
CREATE TABLE IF NOT EXISTS feed_state (
    source  TEXT PRIMARY KEY,
    at      INTEGER NOT NULL,
    ok      INTEGER NOT NULL,
    started INTEGER NOT NULL DEFAULT 0
);
-- 본 글. fresh가 0이면 기준이라 열쇠만 남긴다
CREATE TABLE IF NOT EXISTS feed_items (
    source     TEXT    NOT NULL,
    key        TEXT    NOT NULL,
    first_at   INTEGER NOT NULL,
    last_at    INTEGER NOT NULL,
    fresh      INTEGER NOT NULL,
    title      TEXT    NOT NULL DEFAULT '',
    url        TEXT    NOT NULL DEFAULT '',
    text       TEXT    NOT NULL DEFAULT '',
    whole_line INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (source, key)
);

-- 곧 필요할 자료: 두뇌가 예측한 다음 주제. 예측한 때의 문단 열쇠(baseline)로 뒤에 새로 쓴 문단을 가린다
CREATE TABLE IF NOT EXISTS predictions (
    id          INTEGER PRIMARY KEY,
    at          INTEGER NOT NULL,
    topic       TEXT    NOT NULL,
    why         TEXT    NOT NULL DEFAULT '',
    terms       TEXT    NOT NULL DEFAULT '[]',
    baseline    TEXT    NOT NULL DEFAULT '[]',
    model       TEXT    NOT NULL DEFAULT '',
    status      TEXT    NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'hit', 'missed')),
    resolved_at INTEGER
);

CREATE TABLE IF NOT EXISTS blocks (
    id              INTEGER PRIMARY KEY,
    at              INTEGER NOT NULL,
    kind            TEXT    NOT NULL CHECK (kind IN ('chart', 'table', 'quote', 'photo')),
    current_version INTEGER NOT NULL DEFAULT 0,
    caption         TEXT    NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS block_versions (
    block_id INTEGER NOT NULL REFERENCES blocks(id),
    version  INTEGER NOT NULL,
    at       INTEGER NOT NULL,
    model    TEXT    NOT NULL DEFAULT '',
    request  TEXT    NOT NULL,
    path     TEXT    NOT NULL,
    PRIMARY KEY (block_id, version)
);
CREATE TRIGGER IF NOT EXISTS block_versions_no_update BEFORE UPDATE ON block_versions
BEGIN SELECT RAISE(ABORT, 'block versions are kept'); END;
CREATE TRIGGER IF NOT EXISTS block_versions_no_delete BEFORE DELETE ON block_versions
BEGIN SELECT RAISE(ABORT, 'block versions are kept'); END;
"#;

/// usage 표의 한 줄. `brain` 크레이트를 모르도록 숫자만 받는다
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UsageRow {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub searches: u64,
}

/// 두뇌를 한 번 불러 든 양
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Spent {
    /// 쓰임(`collect`, `chat` 등). 정하는 것은 부르는 쪽이다
    pub job: String,
    /// 사용자가 누르지 않았는데 저절로 부른 것
    pub auto: bool,
    pub failed: bool,
    pub brain: String,
    pub model: String,
    pub usage: UsageRow,
    /// 두뇌가 다른 모델에게 시킨 일에 든 입력 + 출력
    pub helper: u64,
}

/// 쓰임마다 더한 것. `usage`의 입력에는 `helper`가 들어 있지 않다
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SpentRow {
    pub job: String,
    pub auto: bool,
    pub calls: u64,
    pub failed: u64,
    pub usage: UsageRow,
    pub helper: u64,
}

/// 목록에서 사라진 글을 들고 있는 기간(30일)
const FEED_KEEP_MS: i64 = 30 * 24 * 3_600_000;

/// 계속 가져오는 자료원의 글 하나
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedItem {
    pub key: String,
    pub title: String,
    pub url: String,
    pub text: String,
    /// 값을 담은 한 줄이라 전체를 옮겨야 하나
    pub whole_line: bool,
}

/// cards 표의 한 줄. `core::card::Card`를 모르도록 출처와 키워드는 JSON 글로 받는다
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CardRow {
    pub id: String,
    pub kind: String,
    pub about: String,
    pub summary: String,
    /// `[{"title","locator","quote"}]`
    pub sources: String,
    pub keywords: String,
    pub anchor_text: String,
    pub status: String,
    pub trigger_reason: String,
    pub created_at: u64,
}

/// claims 표의 한 줄(검토한 주장). 반박은 JSON 글
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ClaimRow {
    pub sentence_hash: String,
    pub sentence: String,
    pub hesitation: f64,
    pub centrality: f64,
    /// `{"at","model","review","points","conditions"}`. 아직 답이 없으면 `None`
    pub critique: Option<String>,
    /// 견딘 주장인가. 검토하지 못했으면 `None`
    pub survived: Option<bool>,
    /// 검토 뒤 사용자가 문장을 고친 때
    pub edited_after: Option<u64>,
}

/// predictions 표의 한 줄. 목록 칸은 JSON 글
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PredictionRow {
    pub id: i64,
    pub at: u64,
    pub topic: String,
    pub why: String,
    pub terms: String,
    pub baseline: String,
    pub model: String,
    /// open, hit, missed
    pub status: String,
    pub resolved_at: Option<u64>,
}

/// blocks 표의 한 줄. `current_version`이 0이면 아직 만든 버전이 없다
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BlockRow {
    pub id: i64,
    pub at: u64,
    /// chart, table, quote
    pub kind: String,
    pub current_version: i64,
    pub caption: String,
}

/// block_versions 표의 한 줄. `path`는 글 폴더에서 본 버전 폴더(`블록/3/v1`)
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BlockVersionRow {
    pub block_id: i64,
    pub version: i64,
    pub at: u64,
    pub model: String,
    pub request: String,
    pub path: String,
}

/// events 표의 한 줄
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventRow {
    pub id: i64,
    pub at: u64,
    pub kind: String,
    pub data: String,
}

/// sessions 표의 한 줄(압축 결과). 목록 칸은 JSON 글
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionRow {
    pub id: i64,
    pub started_at: u64,
    pub ended_at: Option<u64>,
    pub summary: String,
    pub open_questions: String,
    pub focus: String,
}

/// spans 표의 한 줄. 위치는 UTF-16
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpanRow {
    pub start: usize,
    pub end: usize,
    pub origin: String,
    pub make: Option<i64>,
}

/// 저장해 둔 작성 출처: 그때의 본문과 구간
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedSpans {
    pub hash: String,
    pub text: String,
    pub spans: Vec<SpanRow>,
}

pub struct Store {
    conn: Connection,
}

/// 예전 판의 표를 지금 모양([`SCHEMA`])으로 고친다. 열 때마다 부르고, 고칠 것이 없으면 아무것도 하지 않는다.
/// `CREATE TABLE IF NOT EXISTS`는 이미 있는 표를 건드리지 않으므로, [`SCHEMA`]에 칸을 더하면 여기에도 있어야 한다:
/// 그 칸이 없으면 `ALTER TABLE … ADD COLUMN …`(정의는 SCHEMA와 똑같이). CHECK를 바꾸면 아래 blocks처럼 표를 옮긴다.
/// 빠뜨리면 `upgrade_tests`가 알려 준다. 새 칸의 색인을 만들 수 있게 [`SCHEMA`]보다 먼저 부른다. 표가 아직 없을 수 있다
fn upgrade(conn: &Connection) -> Result<()> {
    // 10-6: 블록 종류에 사진이 생겼다. SQLite는 CHECK를 바꿀 수 없어 표를 새로 만들어 옮긴다
    // 옮기는 동안만 외래 키를 끈다(SQLite 문서의 표 고치기 순서). block_versions의 참조는 이름 그대로 새 표를 가리킨다
    let sql: Option<String> = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'blocks'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    if sql.is_some_and(|sql| !sql.contains("'photo'")) {
        let fk: i64 = conn.query_row("PRAGMA foreign_keys", [], |r| r.get(0))?;
        conn.execute_batch("PRAGMA foreign_keys = OFF;")?;
        let moved = conn.execute_batch(
            "BEGIN;
             CREATE TABLE blocks_new (
                 id              INTEGER PRIMARY KEY,
                 at              INTEGER NOT NULL,
                 kind            TEXT    NOT NULL CHECK (kind IN ('chart', 'table', 'quote', 'photo')),
                 current_version INTEGER NOT NULL DEFAULT 0,
                 caption         TEXT    NOT NULL DEFAULT ''
             );
             INSERT INTO blocks_new (id, at, kind, current_version, caption)
                 SELECT id, at, kind, current_version, caption FROM blocks;
             DROP TABLE blocks;
             ALTER TABLE blocks_new RENAME TO blocks;
             COMMIT;",
        );
        if moved.is_err() {
            let _ = conn.execute_batch("ROLLBACK;");
        }
        if fk == 1 {
            conn.execute_batch("PRAGMA foreign_keys = ON;")?;
        }
        moved?;
        let broken: Option<String> = conn
            .query_row("PRAGMA foreign_key_check", [], |r| r.get(0))
            .ok();
        if let Some(t) = broken {
            return Err(rusqlite::Error::InvalidParameterName(format!(
                "블록 표를 옮긴 뒤 참조가 깨졌습니다: {t}"
            )));
        }
    }
    Ok(())
}

/// 글 옆 기록 폴더의 이름
pub const RECORD_DIR: &str = ".yeobaek";

/// 기록 파일이 들어갈 폴더를 만든다. 글 옆 폴더([`RECORD_DIR`])면 git이 무시하게 한다: 지운 글과 입력 시각이 들어 있어
/// 블로그 저장소의 글을 열고 `git add -A`를 하면 함께 올라간다. 이미 있는 `.gitignore`는 고치지 않는다.
/// 그 파일을 쓰지 못해도 글은 열려야 하므로 실패로 보지 않는다
pub fn make_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    if dir.ends_with(RECORD_DIR)
        && let Ok(mut f) = std::fs::File::create_new(dir.join(".gitignore"))
    {
        use std::io::Write;
        let _ =
            f.write_all("# 여백의 기록. 지운 글이 들어 있어 git에 올리지 않는다\n*\n".as_bytes());
    }
    Ok(())
}

/// 기록 파일이 깨졌는가(데이터베이스가 아니거나 안이 망가짐). 처음부터 끝까지 읽으므로 무엇이 실패했을 때만 부른다.
/// 없거나, 잠겼거나, 권한이 없거나, 디스크가 찬 것은 깨진 것이 아니다
pub fn is_damaged(path: &Path) -> bool {
    use rusqlite::{ErrorCode, OpenFlags};
    // 없는 파일을 만들지 않는다
    let checked = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)
        .and_then(|c| c.query_row("PRAGMA integrity_check(1)", [], |r| r.get::<_, String>(0)));
    match checked {
        Ok(said) => said != "ok",
        Err(e) => matches!(
            e.sqlite_error_code(),
            Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
        ),
    }
}

/// 기록 파일의 이름을 바꾼다. 아직 파일에 옮기지 않은 글이 `-wal`에 있으므로 함께 옮긴다.
/// 본 파일이 먼저다: 도중에 멈춰 `-wal`만 남아도, 새로 만든 빈 파일을 열 때 SQLite가 그것을 버린다
pub fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
    let with = |p: &Path, tail: &str| {
        let mut s = p.as_os_str().to_os_string();
        s.push(tail);
        std::path::PathBuf::from(s)
    };
    std::fs::rename(from, to)?;
    for tail in ["-wal", "-shm"] {
        match std::fs::rename(with(from, tail), with(to, tail)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))?;
        upgrade(&conn)?;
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

    /// 두뇌를 한 번 부른 것을 이벤트로 남긴다. 지울 수도 고칠 수도 없다
    pub fn add_spent(&self, at_ms: u64, s: &Spent) -> Result<()> {
        let u = &s.usage;
        self.conn.execute(
            "INSERT INTO events (at, kind, data) VALUES (?1, ?2, json_object(
                 'job', ?3, 'auto', json(?4), 'failed', json(?5), 'brain', ?6, 'model', ?7,
                 'input', ?8, 'output', ?9, 'cache_read', ?10, 'searches', ?11, 'helper', ?12))",
            params![
                at_ms as i64,
                kind::SPENT,
                s.job,
                s.auto.to_string(),
                s.failed.to_string(),
                s.brain,
                s.model,
                u.input as i64,
                u.output as i64,
                u.cache_read as i64,
                u.searches as i64,
                s.helper as i64
            ],
        )?;
        Ok(())
    }

    /// 이 글에 든 것을 쓰임마다 더한다
    pub fn spent(&self) -> Result<Vec<SpentRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT data ->> 'job', data ->> 'auto', count(*), sum(data ->> 'failed'),
                    sum(data ->> 'input'), sum(data ->> 'output'), sum(data ->> 'cache_read'),
                    sum(data ->> 'searches'), sum(data ->> 'helper')
             FROM events WHERE kind = ?1 GROUP BY 1, 2 ORDER BY 1, 2",
        )?;
        let rows = stmt.query_map(params![kind::SPENT], |r| {
            let n = |i: usize| r.get::<_, i64>(i).map(|v| v as u64);
            Ok(SpentRow {
                job: r.get(0)?,
                auto: r.get(1)?,
                calls: n(2)?,
                failed: n(3)?,
                usage: UsageRow {
                    input: n(4)?,
                    output: n(5)?,
                    cache_read: n(6)?,
                    searches: n(7)?,
                },
                helper: n(8)?,
            })
        })?;
        rows.collect()
    }

    /// usage 표를 모두 더한 것. 글의 기록에서는 쓰임을 남기기 전 판이 적은 양이다
    pub fn usage_total(&self) -> Result<UsageRow> {
        self.conn.query_row(
            "SELECT coalesce(sum(input), 0), coalesce(sum(output), 0),
                    coalesce(sum(cache_read), 0), coalesce(sum(searches), 0) FROM usage",
            [],
            |r| {
                Ok(UsageRow {
                    input: r.get::<_, i64>(0)? as u64,
                    output: r.get::<_, i64>(1)? as u64,
                    cache_read: r.get::<_, i64>(2)? as u64,
                    searches: r.get::<_, i64>(3)? as u64,
                })
            },
        )
    }

    /// 자료원을 한 번 불렀다. `search`가 아니면 출처 확인
    pub fn add_source_call(
        &self,
        source: &str,
        day: &str,
        at_ms: u64,
        search: bool,
        error: Option<&str>,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT INTO source_calls (source, day, searches, lookups) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (source, day) DO UPDATE SET
                 searches = searches + excluded.searches,
                 lookups  = lookups  + excluded.lookups",
            params![source, day, i64::from(search), i64::from(!search)],
        )?;
        self.conn.execute(
            "INSERT INTO source_last (source, at, error) VALUES (?1, ?2, ?3)
             ON CONFLICT (source) DO UPDATE SET at = excluded.at, error = excluded.error",
            params![source, at_ms as i64, error],
        )?;
        Ok(())
    }

    /// 그날 자료원을 부른 횟수: (찾기, 확인)
    pub fn source_calls(&self, source: &str, day: &str) -> Result<(u32, u32)> {
        self.conn
            .query_row(
                "SELECT searches, lookups FROM source_calls WHERE source = ?1 AND day = ?2",
                params![source, day],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map(Option::unwrap_or_default)
    }

    /// 마지막으로 부른 때와 오류(날과 상관없이)
    pub fn source_last(&self, source: &str) -> Result<Option<(u64, Option<String>)>> {
        self.conn
            .query_row(
                "SELECT at, error FROM source_last WHERE source = ?1",
                params![source],
                |r| Ok((r.get::<_, i64>(0)? as u64, r.get(1)?)),
            )
            .optional()
    }

    /// 마지막으로 가져오려 한 때와 성공했는지
    pub fn feed_last(&self, source: &str) -> Result<Option<(u64, bool)>> {
        self.conn
            .query_row(
                "SELECT at, ok FROM feed_state WHERE source = ?1",
                params![source],
                |r| Ok((r.get::<_, i64>(0)?.max(0) as u64, r.get(1)?)),
            )
            .optional()
    }

    pub fn feed_failed(&self, source: &str, at_ms: u64) -> Result<()> {
        self.conn.execute(
            "INSERT INTO feed_state (source, at, ok) VALUES (?1, ?2, 0)
             ON CONFLICT (source) DO UPDATE SET at = excluded.at, ok = 0",
            params![source, at_ms as i64],
        )?;
        Ok(())
    }

    /// 받은 목록을 넣는다. 처음 받은 목록은 기준이고, 그 뒤에 처음 보인 글이 새 글이다. 새 글 수.
    /// 목록에서 사라지고 [`FEED_KEEP_MS`]가 지난 글은 지운다
    pub fn put_feed(&self, source: &str, at_ms: u64, items: &[FeedItem]) -> Result<usize> {
        let at = at_ms as i64;
        let tx = self.conn.unchecked_transaction()?;
        let started: bool = tx
            .query_row(
                "SELECT started FROM feed_state WHERE source = ?1",
                params![source],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(false);
        let mut fresh = 0;
        for i in items {
            let seen = tx.execute(
                "UPDATE feed_items SET last_at = ?3 WHERE source = ?1 AND key = ?2",
                params![source, i.key, at],
            )?;
            if seen > 0 {
                continue;
            }
            let (title, url, text) = if started {
                (i.title.as_str(), i.url.as_str(), i.text.as_str())
            } else {
                ("", "", "")
            };
            tx.execute(
                "INSERT INTO feed_items (source, key, first_at, last_at, fresh, title, url, text, whole_line)
                 VALUES (?1, ?2, ?3, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![source, i.key, at, started, title, url, text, i.whole_line],
            )?;
            fresh += usize::from(started);
        }
        tx.execute(
            "DELETE FROM feed_items WHERE source = ?1 AND last_at < ?2",
            params![source, at - FEED_KEEP_MS],
        )?;
        tx.execute(
            "INSERT INTO feed_state (source, at, ok, started) VALUES (?1, ?2, 1, 1)
             ON CONFLICT (source) DO UPDATE SET at = excluded.at, ok = 1, started = 1",
            params![source, at],
        )?;
        tx.commit()?;
        Ok(fresh)
    }

    /// 들고 있는 새 글, 최근에 보인 것부터
    pub fn fresh_items(&self, source: &str) -> Result<Vec<FeedItem>> {
        let mut stmt = self.conn.prepare(
            "SELECT key, title, url, text, whole_line FROM feed_items
             WHERE source = ?1 AND fresh = 1 ORDER BY first_at DESC, rowid",
        )?;
        let rows = stmt.query_map(params![source], |r| {
            Ok(FeedItem {
                key: r.get(0)?,
                title: r.get(1)?,
                url: r.get(2)?,
                text: r.get(3)?,
                whole_line: r.get(4)?,
            })
        })?;
        rows.collect()
    }

    pub fn drop_feed(&self, source: &str) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("DELETE FROM feed_items WHERE source = ?1", params![source])?;
        tx.execute("DELETE FROM feed_state WHERE source = ?1", params![source])?;
        tx.commit()
    }

    /// `since_ms` 뒤로 친 글자 수. 타이핑만 센다(붙여넣기·되돌리기는 kind나 via가 달라 빠진다)
    pub fn typed_chars_since(&self, since_ms: u64) -> Result<usize> {
        self.typed_chars_between(since_ms, u64::MAX)
    }

    /// [from, to] 사이에 사람이 타이핑한 글자 수
    pub fn typed_chars_between(&self, from_ms: u64, to_ms: u64) -> Result<usize> {
        let mut stmt = self.conn.prepare(
            "SELECT json_extract(data, '$.ins') FROM events
             WHERE kind = 'edit' AND at >= ?1 AND at <= ?2 AND json_extract(data, '$.via') = 'type'",
        )?;
        let rows = stmt.query_map(params![from_ms as i64, clamp(to_ms)], |r| {
            r.get::<_, Option<String>>(0)
        })?;
        let mut n = 0;
        for r in rows {
            n += r?.map(|s| s.chars().count()).unwrap_or(0);
        }
        Ok(n)
    }

    /// 목적 파일이 지난 버전과 다르면 새 버전으로 남긴다. 남겼으면 버전 번호
    pub fn add_purpose_version(&self, at_ms: u64, raw: &str) -> Result<Option<i64>> {
        let last: Option<String> = self
            .conn
            .query_row(
                "SELECT raw FROM purpose_versions ORDER BY version DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        if last.as_deref() == Some(raw) {
            return Ok(None);
        }
        self.conn.execute(
            "INSERT INTO purpose_versions (version, at, raw)
             VALUES ((SELECT COALESCE(MAX(version), 0) + 1 FROM purpose_versions), ?1, ?2)",
            params![at_ms as i64, raw],
        )?;
        Ok(Some(self.purpose_version()?))
    }

    /// 지금 목적 버전(없으면 0)
    pub fn purpose_version(&self) -> Result<i64> {
        self.conn.query_row(
            "SELECT COALESCE(MAX(version), 0) FROM purpose_versions",
            [],
            |r| r.get(0),
        )
    }

    /// 고정한 결정, 고정한 순서대로. 원문 그대로 두뇌에 들어간다
    pub fn pins(&self) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare("SELECT text FROM pins ORDER BY id")?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        rows.collect()
    }

    pub fn add_card(&self, c: &CardRow) -> Result<()> {
        self.conn.execute(
            "INSERT INTO cards (id, kind, about, summary, sources, keywords, anchor_text, status, \
             trigger_reason, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                c.id,
                c.kind,
                c.about,
                c.summary,
                c.sources,
                c.keywords,
                c.anchor_text,
                c.status,
                c.trigger_reason,
                c.created_at as i64
            ],
        )?;
        Ok(())
    }

    /// 카드의 상태를 바꾼다. 그런 카드가 없으면 `false`
    pub fn set_card_status(&self, id: &str, status: &str) -> Result<bool> {
        let n = self.conn.execute(
            "UPDATE cards SET status = ?1 WHERE id = ?2",
            params![status, id],
        )?;
        Ok(n > 0)
    }

    /// 쌓인 카드, 최근 것부터
    pub fn cards(&self) -> Result<Vec<CardRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, kind, about, summary, sources, keywords, anchor_text, status, \
             trigger_reason, created_at FROM cards ORDER BY created_at DESC, rowid DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(CardRow {
                id: r.get(0)?,
                kind: r.get(1)?,
                about: r.get(2)?,
                summary: r.get(3)?,
                sources: r.get(4)?,
                keywords: r.get(5)?,
                anchor_text: r.get(6)?,
                status: r.get(7)?,
                trigger_reason: r.get(8)?,
                created_at: r.get::<_, i64>(9)?.max(0) as u64,
            })
        })?;
        rows.collect()
    }

    /// 검토한 주장을 넣는다. 같은 문장(해시)을 다시 검토하면 바꾼다
    pub fn save_claim(&self, c: &ClaimRow) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO claims (sentence_hash, sentence, hesitation, centrality, critique, \
             survived, edited_after) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                c.sentence_hash,
                c.sentence,
                c.hesitation,
                c.centrality,
                c.critique,
                c.survived,
                c.edited_after.map(|t| t as i64)
            ],
        )?;
        Ok(())
    }

    /// 검토한 주장 모두, 넣은 차례대로
    pub fn claims(&self) -> Result<Vec<ClaimRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT sentence_hash, sentence, hesitation, centrality, critique, survived, edited_after \
             FROM claims ORDER BY rowid",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(ClaimRow {
                sentence_hash: r.get(0)?,
                sentence: r.get(1)?,
                hesitation: r.get(2)?,
                centrality: r.get(3)?,
                critique: r.get(4)?,
                survived: r.get(5)?,
                edited_after: r.get::<_, Option<i64>>(6)?.map(|t| t.max(0) as u64),
            })
        })?;
        rows.collect()
    }

    /// 검토한 문장이 본문에서 사라졌다(고쳐 씀). 처음 한 번만 적는다. 적었으면 `true`
    pub fn mark_claim_edited(&self, hash: &str, at_ms: u64) -> Result<bool> {
        let n = self.conn.execute(
            "UPDATE claims SET edited_after = ?1 WHERE sentence_hash = ?2 AND edited_after IS NULL",
            params![at_ms as i64, hash],
        )?;
        Ok(n > 0)
    }

    /// 예측을 넣는다(`id`는 무시하고 새로 매긴다). 번호를 돌려준다
    pub fn add_prediction(&self, p: &PredictionRow) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO predictions (at, topic, why, terms, baseline, model) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![p.at as i64, p.topic, p.why, p.terms, p.baseline, p.model],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// 예측 모두, 넣은 차례대로
    pub fn predictions(&self) -> Result<Vec<PredictionRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, at, topic, why, terms, baseline, model, status, resolved_at FROM predictions ORDER BY id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(PredictionRow {
                id: r.get(0)?,
                at: r.get::<_, i64>(1)?.max(0) as u64,
                topic: r.get(2)?,
                why: r.get(3)?,
                terms: r.get(4)?,
                baseline: r.get(5)?,
                model: r.get(6)?,
                status: r.get(7)?,
                resolved_at: r.get::<_, Option<i64>>(8)?.map(|t| t.max(0) as u64),
            })
        })?;
        rows.collect()
    }

    /// 열린 예측을 맞음(hit)이나 빗나감(missed)으로 닫는다. 이미 닫혔으면 그대로 두고 `false`
    pub fn resolve_prediction(&self, id: i64, status: &str, at_ms: u64) -> Result<bool> {
        let n = self.conn.execute(
            "UPDATE predictions SET status = ?1, resolved_at = ?2 WHERE id = ?3 AND status = 'open'",
            params![status, at_ms as i64, id],
        )?;
        Ok(n > 0)
    }

    /// 블록을 하나 만든다(버전 없이). 번호를 돌려준다
    pub fn add_block(&self, at_ms: u64, kind: &str) -> Result<i64> {
        self.add_block_from(at_ms, kind, 1)
    }

    /// 번호가 `floor` 이상인 새 블록. 글 폴더에 이미 있는 블록 폴더 번호를 다시 쓰지 않으려고 쓴다
    pub fn add_block_from(&self, at_ms: u64, kind: &str, floor: i64) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO blocks (id, at, kind) \
             VALUES (MAX(?3, COALESCE((SELECT MAX(id) FROM blocks), 0) + 1), ?1, ?2)",
            params![at_ms as i64, kind, floor],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    fn block_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<BlockRow> {
        Ok(BlockRow {
            id: r.get(0)?,
            at: r.get::<_, i64>(1)?.max(0) as u64,
            kind: r.get(2)?,
            current_version: r.get(3)?,
            caption: r.get(4)?,
        })
    }

    pub fn block(&self, id: i64) -> Result<Option<BlockRow>> {
        self.conn
            .query_row(
                "SELECT id, at, kind, current_version, caption FROM blocks WHERE id = ?1",
                [id],
                Self::block_row,
            )
            .optional()
    }

    /// 블록 모두, 만든 차례대로
    pub fn blocks(&self) -> Result<Vec<BlockRow>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, at, kind, current_version, caption FROM blocks ORDER BY id")?;
        let rows = stmt.query_map([], Self::block_row)?;
        rows.collect()
    }

    /// 새 버전을 남기고 지금 버전으로 삼는다. 버전 번호(1부터)를 돌려준다
    pub fn add_block_version(&mut self, v: &BlockVersionRow) -> Result<i64> {
        self.add_block_version_as(v, true)
    }

    /// 버전을 더한다. `current`가 거짓이면 지금 버전은 그대로 둔다(다른 모델로 비교할 때)
    pub fn add_block_version_as(&mut self, v: &BlockVersionRow, current: bool) -> Result<i64> {
        let tx = self.conn.transaction()?;
        let version: i64 = tx.query_row(
            "SELECT COALESCE(MAX(version), 0) + 1 FROM block_versions WHERE block_id = ?1",
            [v.block_id],
            |r| r.get(0),
        )?;
        tx.execute(
            "INSERT INTO block_versions (block_id, version, at, model, request, path) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![v.block_id, version, v.at as i64, v.model, v.request, v.path],
        )?;
        if current {
            tx.execute(
                "UPDATE blocks SET current_version = ?1 WHERE id = ?2",
                params![version, v.block_id],
            )?;
        }
        tx.commit()?;
        Ok(version)
    }

    /// 블록의 버전들, 오래된 것부터
    pub fn block_versions(&self, block_id: i64) -> Result<Vec<BlockVersionRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT block_id, version, at, model, request, path FROM block_versions WHERE block_id = ?1 ORDER BY version",
        )?;
        let rows = stmt.query_map([block_id], |r| {
            Ok(BlockVersionRow {
                block_id: r.get(0)?,
                version: r.get(1)?,
                at: r.get::<_, i64>(2)?.max(0) as u64,
                model: r.get(3)?,
                request: r.get(4)?,
                path: r.get(5)?,
            })
        })?;
        rows.collect()
    }

    /// 지금 버전을 바꾼다(되돌리기). 없는 버전이면 `false`
    pub fn set_block_version(&self, id: i64, version: i64) -> Result<bool> {
        let n = self.conn.execute(
            "UPDATE blocks SET current_version = ?1 WHERE id = ?2 AND EXISTS \
             (SELECT 1 FROM block_versions WHERE block_id = ?2 AND version = ?1)",
            params![version, id],
        )?;
        Ok(n > 0)
    }

    /// 캡션(사용자가 쓴다)
    pub fn set_block_caption(&self, id: i64, caption: &str) -> Result<bool> {
        let n = self.conn.execute(
            "UPDATE blocks SET caption = ?1 WHERE id = ?2",
            params![caption, id],
        )?;
        Ok(n > 0)
    }

    /// 이미 카드에 있는 출처 주소들. 같은 자료를 두 번 쌓지 않으려고
    pub fn card_locators(&self) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT DISTINCT json_extract(s.value, '$.locator') FROM cards, json_each(cards.sources) AS s \
             WHERE json_extract(s.value, '$.locator') IS NOT NULL",
        )?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        rows.collect()
    }

    /// 이 종류들의 최근 이벤트 `limit`개, 오래된 것부터
    pub fn recent_events(&self, kinds: &[&str], limit: usize) -> Result<Vec<EventRow>> {
        let list = kinds.iter().map(|_| "?").collect::<Vec<_>>().join(",");
        let sql = format!(
            "SELECT id, at, kind, data FROM events WHERE kind IN ({list}) ORDER BY id DESC LIMIT {limit}"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(kinds.iter()), event_row)?;
        let mut out = rows.collect::<Result<Vec<_>>>()?;
        out.reverse();
        Ok(out)
    }

    /// [from, to] 사이의 이 종류 이벤트, 오래된 것부터
    pub fn events_between(&self, kind: &str, from_ms: u64, to_ms: u64) -> Result<Vec<EventRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, at, kind, data FROM events WHERE kind = ?1 AND at >= ?2 AND at <= ?3 ORDER BY id",
        )?;
        let rows = stmt.query_map(params![kind, from_ms as i64, clamp(to_ms)], event_row)?;
        rows.collect()
    }

    /// `id` 뒤에 남은 이 종류들의 이벤트, 남긴 차례대로
    pub fn events_after(&self, id: i64, kinds: &[&str]) -> Result<Vec<EventRow>> {
        let list = kinds.iter().map(|k| format!("'{k}'")).collect::<Vec<_>>();
        let sql = format!(
            "SELECT id, at, kind, data FROM events WHERE id > ?1 AND kind IN ({}) ORDER BY id",
            list.join(",")
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([id], event_row)?;
        rows.collect()
    }

    /// 이 종류의 이벤트가 남은 때, 이른 것부터
    pub fn event_times(&self, kind: &str) -> Result<Vec<u64>> {
        let mut stmt = self
            .conn
            .prepare("SELECT at FROM events WHERE kind = ?1 ORDER BY at")?;
        let rows = stmt.query_map([kind], |r| r.get::<_, i64>(0))?;
        rows.map(|r| r.map(|at| at.max(0) as u64)).collect()
    }

    /// 이벤트 하나
    pub fn event(&self, id: i64) -> Result<Option<EventRow>> {
        self.conn
            .query_row(
                "SELECT id, at, kind, data FROM events WHERE id = ?1",
                [id],
                event_row,
            )
            .optional()
    }

    /// 이 종류 중 `data.<field>`가 `value`인 가장 최근 이벤트(예: 요청 번호로 써줘 답 찾기)
    pub fn event_by(&self, kind: &str, field: &str, value: i64) -> Result<Option<EventRow>> {
        self.conn
            .query_row(
                "SELECT id, at, kind, data FROM events \
                 WHERE kind = ?1 AND json_extract(data, '$.' || ?2) = ?3 ORDER BY id DESC LIMIT 1",
                params![kind, field, value],
                event_row,
            )
            .optional()
    }

    /// 작성 출처를 통째로 바꾼다(저장할 때)
    pub fn save_spans(&self, at_ms: u64, hash: &str, text: &str, spans: &[SpanRow]) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("DELETE FROM spans", [])?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO spans (start, \"end\", origin, make) VALUES (?1, ?2, ?3, ?4)",
            )?;
            for s in spans {
                stmt.execute(params![s.start as i64, s.end as i64, s.origin, s.make])?;
            }
        }
        tx.execute(
            "INSERT INTO span_doc (id, at, hash, text) VALUES (1, ?1, ?2, ?3) \
             ON CONFLICT(id) DO UPDATE SET at = excluded.at, hash = excluded.hash, text = excluded.text",
            params![at_ms as i64, hash, text],
        )?;
        tx.commit()
    }

    pub fn saved_spans(&self) -> Result<Option<SavedSpans>> {
        let Some((hash, text)) = self
            .conn
            .query_row("SELECT hash, text FROM span_doc WHERE id = 1", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?
        else {
            return Ok(None);
        };
        let mut stmt = self
            .conn
            .prepare("SELECT start, \"end\", origin, make FROM spans ORDER BY start")?;
        let spans = stmt
            .query_map([], |r| {
                Ok(SpanRow {
                    start: r.get::<_, i64>(0)?.max(0) as usize,
                    end: r.get::<_, i64>(1)?.max(0) as usize,
                    origin: r.get(2)?,
                    make: r.get(3)?,
                })
            })?
            .collect::<Result<Vec<_>>>()?;
        Ok(Some(SavedSpans { hash, text, spans }))
    }

    pub fn last_event_at(&self) -> Result<Option<u64>> {
        self.conn
            .query_row("SELECT MAX(at) FROM events", [], |r| {
                r.get::<_, Option<i64>>(0)
            })
            .map(|v| v.map(|v| v.max(0) as u64))
    }

    /// 세션을 연다. 번호를 돌려준다
    pub fn start_session(&self, at_ms: u64) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO sessions (started_at) VALUES (?1)",
            params![at_ms as i64],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// 닫지 못한 세션(앱이 갑자기 꺼졌을 때). (번호, 시작 시각)
    pub fn unfinished_sessions(&self) -> Result<Vec<(i64, u64)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, started_at FROM sessions WHERE ended_at IS NULL ORDER BY id")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get::<_, i64>(1)?.max(0) as u64)))?;
        rows.collect()
    }

    /// 세션을 닫고 압축 결과를 남긴다
    pub fn finish_session(&self, row: &SessionRow) -> Result<()> {
        self.conn.execute(
            "UPDATE sessions SET ended_at = ?2, summary = ?3, open_questions = ?4, focus = ?5 WHERE id = ?1",
            params![
                row.id,
                row.ended_at.map(|t| t as i64),
                row.summary,
                row.open_questions,
                row.focus
            ],
        )?;
        Ok(())
    }

    /// 무언가 있었던 마지막 세션(요약이 빈 세션은 건너뛴다)
    pub fn last_session(&self) -> Result<Option<SessionRow>> {
        self.conn
            .query_row(
                "SELECT id, started_at, ended_at, summary, open_questions, focus FROM sessions
                 WHERE ended_at IS NOT NULL AND summary != '' ORDER BY id DESC LIMIT 1",
                [],
                |r| {
                    Ok(SessionRow {
                        id: r.get(0)?,
                        started_at: r.get::<_, i64>(1)?.max(0) as u64,
                        ended_at: r.get::<_, Option<i64>>(2)?.map(|t| t.max(0) as u64),
                        summary: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                        open_questions: r.get(4)?,
                        focus: r.get(5)?,
                    })
                },
            )
            .optional()
    }

    pub fn event_count(&self, kind: &str) -> Result<i64> {
        self.conn.query_row(
            "SELECT COUNT(*) FROM events WHERE kind = ?1",
            params![kind],
            |r| r.get(0),
        )
    }
}

fn event_row(r: &rusqlite::Row<'_>) -> Result<EventRow> {
    Ok(EventRow {
        id: r.get(0)?,
        at: r.get::<_, i64>(1)?.max(0) as u64,
        kind: r.get(2)?,
        data: r.get(3)?,
    })
}

/// u64 시각을 SQLite 정수로. "끝 없음"(u64::MAX)은 i64 최댓값
fn clamp(ms: u64) -> i64 {
    i64::try_from(ms).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod shape;

#[cfg(test)]
mod upgrade_tests {
    use super::shape::shape;
    use super::*;

    /// 이미 쓰던 기록의 모양. 고치지 않는다
    const FIRST: &str = include_str!("schema-1.sql");
    /// 표마다 한 줄
    const ROWS: &str = "
        INSERT INTO events (at, kind, data) VALUES (1, 'edit', '{}');
        INSERT INTO cards (id, kind, about, summary, created_at) VALUES ('c', 'evidence', 'a', 's', 1);
        INSERT INTO claims (sentence_hash, sentence) VALUES ('h', '문장');
        INSERT INTO pins (at, text) VALUES (1, '결정');
        INSERT INTO purpose_versions (at, raw) VALUES (1, '목적');
        INSERT INTO sessions (started_at) VALUES (1);
        INSERT INTO spans VALUES (0, 1, 'human', NULL);
        INSERT INTO span_doc VALUES (1, 1, 'h', '글');
        INSERT INTO usage (day, brain, model) VALUES ('d', 'b', 'm');
        INSERT INTO source_calls (source, day) VALUES ('s', 'd');
        INSERT INTO source_last (source, at) VALUES ('s', 1);
        INSERT INTO feed_state (source, at, ok) VALUES ('s', 1, 1);
        INSERT INTO feed_items (source, key, first_at, last_at, fresh) VALUES ('s', 'k', 1, 1, 1);
        INSERT INTO predictions (at, topic) VALUES (1, '주제');
        INSERT INTO blocks (at, kind) VALUES (1, 'chart');
        INSERT INTO block_versions (block_id, version, at, request, path) VALUES (1, 1, 1, 'r', 'p');";

    /// 쓰던 기록을 열면 새 기록과 모양이 같고, 적힌 것은 그대로다. 두 번 열어도 같다
    #[test]
    fn a_record_in_use_gets_the_shape_of_a_new_one() {
        let dir = std::env::temp_dir().join(format!("yeobaek-store-1-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("first.db");
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(FIRST).unwrap();
        conn.execute_batch(ROWS).unwrap();
        let tables: Vec<String> = shape(&conn)
            .into_keys()
            .filter_map(|n| n.strip_prefix("table ").map(String::from))
            .collect();
        drop(conn);
        let new = shape(&Store::open_in_memory().unwrap().conn);
        for _ in 0..2 {
            let old = Store::open(&path).unwrap();
            let now = shape(&old.conn);
            for (name, want) in &new {
                assert_eq!(
                    now.get(name),
                    Some(want),
                    "{name}: 쓰던 기록에서는 모양이 다르다. upgrade()에 옮기는 코드를 넣을 것(schema-1.sql은 고치지 않는다)"
                );
            }
            for t in &tables {
                let n: i64 = old
                    .conn
                    .query_row(&format!("SELECT count(*) FROM {t}"), [], |r| r.get(0))
                    .unwrap();
                assert_eq!(n, 1, "{t}");
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// 10-5 판의 글 기록을 열면 블록과 버전은 그대로 두고 사진 블록을 넣을 수 있게 고친다
    #[test]
    fn old_blocks_table_takes_photos_after_open() {
        let dir = std::env::temp_dir().join(format!("yeobaek-store-up-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("old.db");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(&FIRST.replace(", 'photo'", "")).unwrap();
            conn.execute("INSERT INTO blocks (at, kind) VALUES (1, 'chart')", [])
                .unwrap();
            conn.execute(
                "INSERT INTO block_versions (block_id, version, at, request, path) VALUES (1, 1, 1, 'r', 'p')",
                [],
            )
            .unwrap();
            assert!(
                conn.execute("INSERT INTO blocks (at, kind) VALUES (1, 'photo')", [])
                    .is_err()
            );
        }
        let mut s = Store::open(&path).unwrap();
        assert_eq!(s.blocks().unwrap().len(), 1);
        assert_eq!(s.block_versions(1).unwrap().len(), 1);
        let id = s.add_block(2, "photo").unwrap();
        assert_eq!(id, 2);
        // 비교 버전은 지금 버전을 바꾸지 않는다
        let v = s
            .add_block_version_as(
                &BlockVersionRow {
                    block_id: 1,
                    at: 3,
                    request: "r2".into(),
                    path: "p2".into(),
                    ..Default::default()
                },
                false,
            )
            .unwrap();
        assert_eq!(v, 2);
        assert_eq!(s.block(1).unwrap().unwrap().current_version, 0);
        // 트리거는 그대로
        assert!(s.conn.execute("DELETE FROM block_versions", []).is_err());
        drop(s);
        Store::open(&path).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 아직 `-wal`에만 있는 기록도 함께 옮겨지고, 그 자리에 새로 만든 기록에 섞이지 않는다
    #[test]
    fn rename_takes_what_is_still_in_the_wal() {
        let dir = std::env::temp_dir().join(format!("yeobaek-store-wal-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (from, to) = (dir.join("a.db"), dir.join("b.db"));
        assert!(!is_damaged(&from), "없는 것은 깨진 것이 아니다");
        assert!(!from.exists());
        let s = Store::open(&from).unwrap();
        s.append_event(1, kind::ASK, "{}").unwrap();
        // 닫지 않고 꺼진 것처럼: 열린 채로 베낀다
        let crashed = dir.join("c.db");
        std::fs::copy(&from, &crashed).unwrap();
        std::fs::copy(dir.join("a.db-wal"), dir.join("c.db-wal")).unwrap();
        rename(&crashed, &to).unwrap();
        assert!(!dir.join("c.db-wal").exists());
        let count = |p: &Path| Store::open(p).unwrap().event_count(kind::ASK).unwrap();
        assert_eq!((count(&to), count(&crashed)), (1, 0));
        drop(s);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn block_versions_are_kept_and_current_can_go_back() {
        let mut s = Store::open_in_memory().unwrap();
        let id = s.add_block(1, "chart").unwrap();
        assert!(s.add_block(1, "picture").is_err(), "모르는 종류");
        assert_eq!(s.block(id).unwrap().unwrap().current_version, 0);
        let v = |n: &str| BlockVersionRow {
            block_id: id,
            at: 2,
            model: "mock/m".into(),
            request: n.into(),
            path: format!("블록/{id}/v?"),
            ..Default::default()
        };
        assert_eq!(s.add_block_version(&v("막대로")).unwrap(), 1);
        assert_eq!(s.add_block_version(&v("선으로")).unwrap(), 2);
        assert_eq!(s.block(id).unwrap().unwrap().current_version, 2);
        assert!(s.set_block_version(id, 1).unwrap());
        assert!(!s.set_block_version(id, 9).unwrap());
        assert_eq!(s.block(id).unwrap().unwrap().current_version, 1);
        let vs = s.block_versions(id).unwrap();
        assert_eq!(
            vs.iter().map(|v| v.request.as_str()).collect::<Vec<_>>(),
            ["막대로", "선으로"]
        );
        assert!(s.set_block_caption(id, "그림 1").unwrap());
        assert_eq!(s.blocks().unwrap()[0].caption, "그림 1");
        // 버전은 고치거나 지울 수 없다
        assert!(
            s.conn
                .execute("UPDATE block_versions SET request = 'x'", [])
                .is_err()
        );
        assert!(s.conn.execute("DELETE FROM block_versions", []).is_err());
    }

    #[test]
    fn predictions_are_added_listed_and_resolved_once() {
        let s = Store::open_in_memory().unwrap();
        let id = s
            .add_prediction(&PredictionRow {
                at: 5,
                topic: "위치 인코딩".into(),
                terms: "[\"위치\"]".into(),
                ..Default::default()
            })
            .unwrap();
        let got = s.predictions().unwrap();
        assert_eq!(
            (got[0].id, got[0].status.as_str(), got[0].at),
            (id, "open", 5)
        );
        assert!(s.resolve_prediction(id, "hit", 9).unwrap());
        assert!(!s.resolve_prediction(id, "missed", 10).unwrap());
        let got = s.predictions().unwrap();
        assert_eq!(
            (got[0].status.as_str(), got[0].resolved_at),
            ("hit", Some(9))
        );
        assert!(
            s.resolve_prediction(id, "maybe", 11).is_ok(),
            "닫힌 것은 건드리지 않는다"
        );
        let id2 = s.add_prediction(&PredictionRow::default()).unwrap();
        assert!(
            s.resolve_prediction(id2, "maybe", 11).is_err(),
            "정해진 값만"
        );
    }

    #[test]
    fn claims_are_saved_replaced_and_marked_edited_once() {
        let s = Store::open_in_memory().unwrap();
        let mut c = ClaimRow {
            sentence_hash: "h1".into(),
            sentence: "주장.".into(),
            hesitation: 1.5,
            centrality: 0.5,
            ..Default::default()
        };
        s.save_claim(&c).unwrap();
        c.critique = Some("{}".into());
        c.survived = Some(true);
        s.save_claim(&c).unwrap();
        let got = s.claims().unwrap();
        assert_eq!(got, vec![c]);
        assert!(s.mark_claim_edited("h1", 10).unwrap());
        assert!(!s.mark_claim_edited("h1", 20).unwrap());
        assert_eq!(s.claims().unwrap()[0].edited_after, Some(10));
    }

    #[test]
    fn cards_are_listed_newest_first_with_their_locators() {
        let s = Store::open_in_memory().unwrap();
        let card = |id: &str, at: u64, url: &str| CardRow {
            id: id.into(),
            kind: "evidence".into(),
            sources: format!(r#"[{{"title":"t","locator":"{url}","quote":"q"}}]"#),
            status: "new".into(),
            created_at: at,
            ..Default::default()
        };
        s.add_card(&card("a", 1, "https://a.example")).unwrap();
        s.add_card(&card("b", 2, "https://b.example")).unwrap();
        let ids: Vec<_> = s.cards().unwrap().into_iter().map(|c| c.id).collect();
        assert_eq!(ids, ["b", "a"]);
        let mut urls = s.card_locators().unwrap();
        urls.sort();
        assert_eq!(urls, ["https://a.example", "https://b.example"]);
    }

    #[test]
    fn sessions_open_close_and_last_with_content() {
        let s = Store::open_in_memory().unwrap();
        let a = s.start_session(10).unwrap();
        let b = s.start_session(20).unwrap();
        assert_eq!(s.unfinished_sessions().unwrap(), [(a, 10), (b, 20)]);
        s.finish_session(&SessionRow {
            id: a,
            ended_at: Some(15),
            summary: "412자 씀".into(),
            open_questions: "[]".into(),
            focus: "[]".into(),
            ..Default::default()
        })
        .unwrap();
        // 빈 세션은 지난 세션으로 치지 않는다
        s.finish_session(&SessionRow {
            id: b,
            ended_at: Some(25),
            open_questions: "[]".into(),
            focus: "[]".into(),
            ..Default::default()
        })
        .unwrap();
        assert!(s.unfinished_sessions().unwrap().is_empty());
        let last = s.last_session().unwrap().unwrap();
        assert_eq!((last.id, last.started_at, last.ended_at), (a, 10, Some(15)));
    }

    #[test]
    fn recent_events_and_ranges() {
        let s = Store::open_in_memory().unwrap();
        for (at, k) in [
            (1, kind::ASK),
            (2, kind::EDIT),
            (3, kind::ANSWER),
            (4, kind::ASK),
        ] {
            s.append_event(at, k, "{}").unwrap();
        }
        let r = s.recent_events(&[kind::ASK, kind::ANSWER], 2).unwrap();
        assert_eq!(r.iter().map(|e| e.at).collect::<Vec<_>>(), [3, 4]);
        assert_eq!(s.events_between(kind::ASK, 2, 10).unwrap().len(), 1);
        assert_eq!(s.last_event_at().unwrap(), Some(4));
    }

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
    fn typed_chars_count_only_typing_since() {
        let s = Store::open_in_memory().unwrap();
        s.append_event(5, kind::EDIT, r#"{"ins":"오래전","via":"type"}"#)
            .unwrap();
        s.append_event(10, kind::EDIT, r#"{"ins":"한글","via":"type"}"#)
            .unwrap();
        s.append_event(11, kind::EDIT, r#"{"ins":"","via":"delete"}"#)
            .unwrap();
        s.append_event(12, kind::EDIT, r#"{"ins":"되돌림","via":"undo"}"#)
            .unwrap();
        s.append_event(13, kind::PASTE, r#"{"ins":"붙임","via":"paste"}"#)
            .unwrap();
        assert_eq!(s.typed_chars_since(10).unwrap(), 2);
    }

    #[test]
    fn purpose_versions_only_on_change() {
        let s = Store::open_in_memory().unwrap();
        assert_eq!(s.purpose_version().unwrap(), 0);
        assert_eq!(s.add_purpose_version(1, "가").unwrap(), Some(1));
        assert_eq!(s.add_purpose_version(2, "가").unwrap(), None);
        assert_eq!(s.add_purpose_version(3, "나").unwrap(), Some(2));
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
    fn what_was_spent_adds_up_per_job() {
        let s = Store::open_in_memory().unwrap();
        let one = |job: &str, auto, failed, input| Spent {
            job: job.into(),
            auto,
            failed,
            brain: "mock".into(),
            model: "따옴표\" 이름".into(),
            usage: UsageRow {
                input,
                output: 5,
                cache_read: 7,
                searches: 1,
            },
            helper: 100,
        };
        assert!(s.spent().unwrap().is_empty());
        s.add_spent(1, &one("collect", true, false, 10)).unwrap();
        s.add_spent(2, &one("collect", true, true, 20)).unwrap();
        s.add_spent(3, &one("suggest", true, false, 1)).unwrap();
        s.add_spent(4, &one("suggest", false, false, 2)).unwrap();
        let rows = s.spent().unwrap();
        let brief: Vec<_> = rows
            .iter()
            .map(|r| (r.job.as_str(), r.auto, r.calls, r.failed, r.usage.input))
            .collect();
        assert_eq!(
            brief,
            [
                ("collect", true, 2, 1, 30),
                ("suggest", false, 1, 0, 2),
                ("suggest", true, 1, 0, 1)
            ]
        );
        let c = &rows[0];
        assert_eq!((c.usage.output, c.usage.cache_read), (10, 14));
        assert_eq!((c.usage.searches, c.helper), (2, 200));
        // 하루 한도의 표와는 따로다
        assert_eq!(s.usage_total().unwrap(), UsageRow::default());
        s.add_usage("d", "b", "m", &c.usage).unwrap();
        s.add_usage("e", "b", "m", &c.usage).unwrap();
        assert_eq!(s.usage_total().unwrap().input, 60);
    }

    #[test]
    fn events_cannot_be_changed_or_deleted() {
        let s = Store::open_in_memory().unwrap();
        s.append_event(1, kind::EDIT, "{}").unwrap();
        assert!(s.conn.execute("UPDATE events SET kind = 'x'", []).is_err());
        assert!(s.conn.execute("DELETE FROM events", []).is_err());
        assert_eq!(s.event_count(kind::EDIT).unwrap(), 1);
    }

    #[test]
    fn spans_are_replaced_on_save_and_make_results_found_by_id() {
        let s = Store::open_in_memory().unwrap();
        assert!(s.saved_spans().unwrap().is_none());
        let row = |a, b, o: &str, m| SpanRow {
            start: a,
            end: b,
            origin: o.into(),
            make: m,
        };
        s.save_spans(
            1,
            "h1",
            "가나다",
            &[row(0, 1, "human", None), row(1, 3, "ai_write", Some(7))],
        )
        .unwrap();
        s.save_spans(2, "h2", "가나", &[row(0, 2, "unknown", None)])
            .unwrap();
        let saved = s.saved_spans().unwrap().unwrap();
        assert_eq!((saved.hash.as_str(), saved.text.as_str()), ("h2", "가나"));
        assert_eq!(saved.spans, [row(0, 2, "unknown", None)]);
        // 모르는 출처는 받지 않는다
        assert!(
            s.save_spans(3, "h3", "x", &[row(0, 1, "robot", None)])
                .is_err()
        );
        assert_eq!(
            s.saved_spans().unwrap().unwrap().hash,
            "h2",
            "실패하면 앞 기록이 남는다"
        );

        let id = s
            .append_event(5, kind::MAKE, r#"{"instruction":"써줘"}"#)
            .unwrap();
        s.append_event(6, kind::MADE, &format!(r#"{{"make":{id},"text":"첫 답"}}"#))
            .unwrap();
        s.append_event(
            7,
            kind::MADE,
            &format!(r#"{{"make":{},"text":"남의 답"}}"#, id + 100),
        )
        .unwrap();
        let made = s.event_by(kind::MADE, "make", id).unwrap().unwrap();
        assert!(made.data.contains("첫 답"));
        assert_eq!(s.event(id).unwrap().unwrap().kind, kind::MAKE);
        assert!(s.event_by(kind::MADE, "make", 9999).unwrap().is_none());
    }

    #[test]
    fn feed_items_are_new_only_after_the_first_list() {
        let s = Store::open_in_memory().unwrap();
        let item = |k: &str| FeedItem {
            key: k.into(),
            title: k.into(),
            url: String::new(),
            text: "글".into(),
            whole_line: false,
        };
        let day = 24 * 3_600_000;
        // 첫 시도가 실패해도 그다음 첫 목록이 기준이다
        s.feed_failed("a", 1).unwrap();
        assert_eq!(s.feed_last("a").unwrap(), Some((1, false)));
        assert_eq!(s.put_feed("a", 2, &[item("1"), item("2")]).unwrap(), 0);
        assert_eq!(s.put_feed("a", day, &[item("2"), item("3")]).unwrap(), 1);
        assert_eq!(s.fresh_items("a").unwrap(), [item("3")]);
        assert_eq!(s.fresh_items("b").unwrap(), []);
        // 목록에 남아 있는 옛 글은 오래되어도 새 글이 되지 않는다. 사라진 글만 지운다
        for d in [20, 40, 60] {
            assert_eq!(s.put_feed("a", d * day, &[item("2")]).unwrap(), 0);
        }
        assert_eq!(s.fresh_items("a").unwrap(), []);
        s.drop_feed("a").unwrap();
        assert_eq!(s.feed_last("a").unwrap(), None);
        assert_eq!(s.put_feed("a", 61 * day, &[item("9")]).unwrap(), 0);
    }
}
