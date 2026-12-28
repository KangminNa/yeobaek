//! 서재. 사용자가 고른 폴더 하나에 글, 자료, 가져온 세션이 쌓인다.
//! 원본은 옮기거나 이름을 바꾸지 않는다. 색인 DB는 뿌리 밖(앱 데이터 폴더)에 둔다.
//!
//! - [`root`]: 서재로 쓸 수 있는 폴더인가(동기화 폴더, 네트워크 드라이브 거부)
//! - [`claude_code`]: Claude Code 지난 대화 읽기
//! - [`redact`]: 가져오기 전에 키·토큰·비밀번호처럼 보이는 글 지우기
//! - [`Index`]: 색인. 가져온 말은 누가 했는지와 함께 `turns`에, 사본은 서재 `세션/`에 둔다

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

pub mod claude_code;
pub mod decode;
pub mod extract;
pub mod redact;
pub mod root;
pub mod search;

/// 뿌리 아래 폴더
pub const DIRS: [&str; 3] = ["글", "자료", "세션"];

#[derive(Debug, Clone)]
pub struct Library {
    root: PathBuf,
}

impl Library {
    /// 서재 뿌리를 연다. 없는 하위 폴더만 만들고, 있는 파일은 건드리지 않는다.
    pub fn init(root: impl Into<PathBuf>) -> io::Result<Self> {
        let root = root.into();
        for d in DIRS {
            fs::create_dir_all(root.join(d))?;
        }
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// 서재로 쓸 수 있는 폴더인지 보고 연다
    pub fn open(path: &Path, probe: &dyn root::Probe) -> Result<Self, String> {
        let root = root::check(path, probe).map_err(|r| r.to_string())?;
        Self::init(&root).map_err(|e| format!("{}: {e}", root.display()))
    }

    /// 이 제목의 글 폴더(있든 없든)
    pub fn doc_dir(&self, title: &str) -> PathBuf {
        self.root.join("글").join(folder_name(title))
    }

    /// 새 글 폴더(`글/<제목>/본문.txt`)를 만든다. 같은 제목이 있으면 만들지 않는다.
    /// 폴더 이름에 못 쓰는 글자는 닮은 글자로 바꾼다([`folder_name`])
    pub fn new_doc(&self, title: &str) -> Result<PathBuf, String> {
        let title = title.trim();
        if title.is_empty() {
            return Err("제목을 적어 주세요".into());
        }
        if title.chars().count() > 80 {
            return Err("제목이 너무 깁니다(80자까지)".into());
        }
        if title.chars().any(char::is_control) {
            return Err("제목은 한 줄로 적어 주세요".into());
        }
        let dir = self.doc_dir(title);
        if dir.exists() {
            return Err(format!("같은 제목의 글이 있습니다: {title}"));
        }
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let body = dir.join("본문.txt");
        fs::write(&body, "").map_err(|e| e.to_string())?;
        Ok(body)
    }

    /// 서재의 글(`글/*/본문.txt`), 최근에 고친 것부터
    pub fn docs(&self) -> Vec<PathBuf> {
        let mut out: Vec<(std::time::SystemTime, PathBuf)> = fs::read_dir(self.root.join("글"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path().join("본문.txt"))
            .filter(|p| p.is_file())
            .map(|p| {
                let t = p
                    .metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(std::time::UNIX_EPOCH);
                (t, p)
            })
            .collect();
        out.sort_by_key(|(t, _)| std::cmp::Reverse(*t));
        out.into_iter().map(|(_, p)| p).collect()
    }
}

/// 폴더 이름에 쓸 수 없는 글자와, 대신 쓰는 닮은 글자(전각). 맥은 `/`와 `:`만 막지만, 윈도에 옮겨도 열리게 모두 바꾼다
const LOOKALIKES: [(char, char); 10] = [
    ('/', '／'),
    ('\\', '＼'),
    (':', '：'),
    ('*', '＊'),
    ('?', '？'),
    ('"', '＂'),
    ('<', '＜'),
    ('>', '＞'),
    ('|', '｜'),
    ('.', '．'),
];

/// 제목 → 폴더 이름. 점은 앞(숨은 폴더가 된다)과 끝(윈도가 떼어 버린다)에 있을 때만 바꾼다
pub fn folder_name(title: &str) -> String {
    let start = title.len() - title.trim_start_matches('.').len();
    let end = title.trim_end_matches('.').len();
    title
        .char_indices()
        .map(
            |(i, c)| match LOOKALIKES.iter().find(|(from, _)| *from == c) {
                Some(('.', _)) if (start..end).contains(&i) => c,
                Some((_, to)) => *to,
                None => c,
            },
        )
        .collect()
}

/// 폴더 이름 → 보여 줄 제목([`folder_name`]의 거꾸로)
pub fn title_of_folder(name: &str) -> String {
    let back = |c| LOOKALIKES.iter().find(|(_, to)| *to == c).map(|l| l.0);
    name.chars().map(|c| back(c).unwrap_or(c)).collect()
}

/// 가져오기 결과
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Imported {
    /// 새로 가져오거나 다시 가져온 대화 수
    pub sessions: usize,
    /// 지난번과 같아서 건너뛴 대화 수
    pub unchanged: usize,
    /// 새로 넣은 말 수
    pub turns: usize,
    /// 지운 비밀 수
    pub redacted: usize,
    /// 읽지 못한 파일(경로와 까닭)
    pub failed: Vec<String>,
}

/// 가져온 대화를 지운 결과
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Forgotten {
    /// 지운 대화 수
    pub sessions: usize,
    /// 지운 말 수
    pub turns: usize,
    /// 지우지 못한 사본(경로와 까닭)
    pub left: Vec<String>,
    /// 이 서재에 사본이 없던 대화 수. 서재를 옮겼으면 예전 서재에 남아 있다
    pub elsewhere: usize,
    /// 색인 파일을 새로 쓰지 못해 지운 글자의 조각이 남았을 수 있다
    pub traces: bool,
}

/// 서재 색인
pub struct Index {
    pub(crate) conn: Connection,
}

impl Index {
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        Ok(Self {
            conn: open_index(path)?,
        })
    }

    pub fn in_memory() -> rusqlite::Result<Self> {
        Ok(Self {
            conn: open_index_in_memory()?,
        })
    }

    /// Claude Code 대화를 가져온다. 지난번과 같은 파일은 건너뛰고, 늘어난 파일은 새 말만 더한다.
    /// 말마다 비밀을 지운 뒤 색인(`turns`, 글자 검색)에 넣고, 서재 `세션/claude-code/<프로젝트>/<세션>.jsonl`에
    /// 지운 글로 된 읽기 전용 사본을 둔다. 원래 기록 파일은 읽기만 한다
    pub fn import_claude_code(
        &mut self,
        lib: &Library,
        found: &[claude_code::Found],
        now_ms: u64,
    ) -> Imported {
        let mut out = Imported::default();
        for f in found {
            match self.import_one(lib, f, now_ms) {
                Ok(None) => out.unchanged += 1,
                Ok(Some((turns, redacted))) => {
                    out.sessions += 1;
                    out.turns += turns;
                    out.redacted += redacted;
                }
                Err(e) => out.failed.push(format!("{}: {e}", f.path.display())),
            }
        }
        out
    }

    fn import_one(
        &mut self,
        lib: &Library,
        f: &claude_code::Found,
        now_ms: u64,
    ) -> Result<Option<(usize, usize)>, String> {
        let bytes = fs::read(&f.path).map_err(|e| e.to_string())?;
        let hash = content_hash(&bytes);
        let path_key = f.path.to_string_lossy().into_owned();
        let before: Option<String> = self
            .conn
            .query_row(
                "SELECT hash FROM imports WHERE path = ?1",
                [&path_key],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        if before.as_deref() == Some(hash.as_str()) {
            return Ok(None);
        }
        let turns = claude_code::read(&f.path).map_err(|e| e.to_string())?;
        let mut redacted = 0;
        let clean: Vec<claude_code::Turn> = turns
            .into_iter()
            .map(|mut t| {
                let (text, n) = redact::scrub(&t.text);
                redacted += n;
                t.text = text;
                t
            })
            .collect();

        // 사본(읽기 전용). 늘어난 파일이면 통째로 다시 쓴다
        let dir = lib.root().join("세션").join(claude_code::SOURCE);
        let copy = copy_path(&dir, &f.project, &f.session_id);
        if let Some(d) = copy.parent() {
            fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let lines: String = clean
            .iter()
            .map(|t| {
                serde_json::json!({"uid": t.uid, "at": t.at_ms, "speaker": t.speaker, "text": t.text})
                    .to_string()
                    + "\n"
            })
            .collect();
        write_read_only(&copy, &lines).map_err(|e| format!("{}: {e}", copy.display()))?;

        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        let mut added = 0;
        for t in &clean {
            let n = tx
                .execute(
                    "INSERT OR IGNORE INTO turns (source, session_id, uid, at, speaker, text) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![claude_code::SOURCE, f.session_id, t.uid, t.at_ms as i64, t.speaker.as_str(), t.text],
                )
                .map_err(|e| e.to_string())?;
            if n == 1 {
                tx.execute(
                    "INSERT INTO turns_fts (rowid, text) VALUES (last_insert_rowid(), ?1)",
                    [&t.text],
                )
                .map_err(|e| e.to_string())?;
                added += 1;
            }
        }
        tx.execute(
            "INSERT INTO imports (path, hash, source, session_id, project, imported_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
             ON CONFLICT(path) DO UPDATE SET hash = excluded.hash, imported_at = excluded.imported_at",
            params![path_key, hash, claude_code::SOURCE, f.session_id, f.project, now_ms as i64],
        )
        .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(Some((added, redacted)))
    }

    /// 가져온 Claude Code 대화를 색인과 서재의 사본에서 모두 지운다. 원래 기록 파일과 색인한 자료는 그대로 둔다.
    /// 놓친 비밀이 들어 있을 수 있으므로 색인 파일의 빈 자리에도 남기지 않는다
    pub fn forget_claude_code(&mut self, lib: Option<&Library>) -> Result<Forgotten, String> {
        let e = |e: rusqlite::Error| e.to_string();
        let source = claude_code::SOURCE;
        let turns = self.turn_count(source).map_err(e)?;
        let copies: Vec<(String, String)> = self
            .conn
            .prepare("SELECT DISTINCT project, session_id FROM imports WHERE source = ?1")
            .and_then(|mut st| {
                st.query_map([source], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect()
            })
            .map_err(e)?;
        let dir = lib.map(|l| l.root().join("세션").join(source));
        let elsewhere = copies
            .iter()
            .filter(|(project, session)| {
                !dir.as_ref()
                    .is_some_and(|d| copy_path(d, project, session).is_file())
            })
            .count();

        // 끝에 파일을 새로 써야 흔적까지 없어진다. 그럴 자리가 있는지 먼저 해 본다:
        // 디스크가 모자라면 아무것도 지우지 않고 알린다(다시 누를 수 있게)
        self.conn.execute_batch("VACUUM").map_err(|e| {
            format!("색인 파일을 정리하지 못했습니다(디스크 여유를 확인해 주세요): {e}")
        })?;
        // 글자 색인은 지운 줄의 글자를 한동안 품고 있어 새로 만든다
        let tx = self.conn.transaction().map_err(e)?;
        tx.execute("DELETE FROM turns WHERE source = ?1", [source])
            .map_err(e)?;
        tx.execute("DELETE FROM imports WHERE source = ?1", [source])
            .map_err(e)?;
        tx.execute_batch("DROP TABLE turns_fts").map_err(e)?;
        tx.execute_batch(INDEX_SCHEMA).map_err(e)?;
        tx.execute_batch("INSERT INTO turns_fts (rowid, text) SELECT id, text FROM turns")
            .map_err(e)?;
        tx.commit().map_err(e)?;
        // SQLite는 지운 글자를 파일의 빈 자리에 남긴다(`secure_delete`를 켜도 쪽을 합칠 때의 조각은 남는다)
        let traces = self.conn.execute_batch("VACUUM").is_err();

        Ok(Forgotten {
            sessions: copies.len(),
            turns,
            left: dir.map(|d| remove_copies(&d)).unwrap_or_default(),
            elsewhere,
            traces,
        })
    }

    /// 원래 기록이 사라져, 지우면 다시 가져올 수 없는 대화 수
    pub fn only_copies(&self, source: &str) -> rusqlite::Result<usize> {
        let mut st = self
            .conn
            .prepare("SELECT path FROM imports WHERE source = ?1")?;
        let paths = st.query_map([source], |r| r.get::<_, String>(0))?;
        let mut n = 0;
        for p in paths {
            n += usize::from(!Path::new(&p?).exists());
        }
        Ok(n)
    }

    /// 가져온 말 수(출처별)
    pub fn turn_count(&self, source: &str) -> rusqlite::Result<usize> {
        self.conn.query_row(
            "SELECT count(*) FROM turns WHERE source = ?1",
            [source],
            |r| r.get::<_, i64>(0).map(|n| n as usize),
        )
    }

    /// 가져온 말에서 글자로 찾는다(세 글자 이상). (말한 사람, 글)
    pub fn search_turns(&self, query: &str) -> rusqlite::Result<Vec<(String, String)>> {
        let q = format!("\"{}\"", query.replace('"', "\"\""));
        let mut st = self.conn.prepare(
            "SELECT t.speaker, t.text FROM turns_fts f JOIN turns t ON t.id = f.rowid WHERE turns_fts MATCH ?1 ORDER BY t.at",
        )?;
        let rows = st.query_map([q], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect()
    }
}

/// 폴더·파일 이름으로 쓸 수 있게
fn safe_name(s: &str) -> String {
    let t: String = s
        .chars()
        .map(|c| {
            if c.is_control() || r#"/\:*?"<>|"#.contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let t = t.trim_start_matches('.').trim().to_string();
    if t.is_empty() { "_".into() } else { t }
}

/// 대화 사본의 자리: `<프로젝트>/<세션>.jsonl`
fn copy_path(dir: &Path, project: &str, session: &str) -> PathBuf {
    dir.join(safe_name(project))
        .join(format!("{}.jsonl", safe_name(session)))
}

/// 대화 사본을 지운다. 사본의 자리에 있는 `.jsonl` 파일만 지우고, 사용자가 둔 다른 파일과 바로 가기 폴더는 건드리지 않는다.
/// 지우지 못한 것을 돌려준다
fn remove_copies(dir: &Path) -> Vec<String> {
    let mut left = Vec::new();
    let list = |d: &Path, left: &mut Vec<String>| match fs::read_dir(d) {
        Ok(it) => it.flatten().collect::<Vec<_>>(),
        Err(e) => {
            if e.kind() != io::ErrorKind::NotFound {
                left.push(format!("{}: {e}", d.display()));
            }
            Vec::new()
        }
    };
    for project in list(dir, &mut left) {
        if !project.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        for f in list(&project.path(), &mut left) {
            let path = f.path();
            if path.extension().is_none_or(|x| x != "jsonl")
                || !f.file_type().is_ok_and(|t| t.is_file())
            {
                continue;
            }
            // 읽기 전용이면 지우지 못하는 운영체제가 있다
            let _ = writable(&path);
            if let Err(e) = fs::remove_file(&path) {
                left.push(format!("{}: {e}", path.display()));
            }
        }
        // 비었을 때만 지워진다
        let _ = fs::remove_dir(project.path());
    }
    let _ = fs::remove_dir(dir);
    left
}

fn writable(path: &Path) -> io::Result<()> {
    let mut p = fs::metadata(path)?.permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    p.set_readonly(false);
    fs::set_permissions(path, p)
}

/// 읽기 전용 사본을 (다시) 쓴다
fn write_read_only(path: &Path, text: &str) -> io::Result<()> {
    if path.exists() {
        writable(path)?;
    }
    fs::write(path, text)?;
    let mut p = fs::metadata(path)?.permissions();
    p.set_readonly(true);
    fs::set_permissions(path, p)
}

/// 같은 내용을 알아보는 해시(blake3)
pub fn content_hash(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

// chunks_fts, turns_fts는 trigram 토크나이저를 쓴다. 기본(unicode61)은 공백으로 자르므로
// "인코딩에서"에서 "인코딩"을 못 찾는다. trigram은 세 글자 미만 검색어를 못 쓰니
// 두 글자 낱말("모델")은 따로 처리해야 한다(6단계에서 결정).
const INDEX_SCHEMA: &str = r#"
-- 색인한 파일(서재 뿌리에서 본 경로, `/`로 잇는다). 크기와 고친 시각이 같으면 다시 읽지 않는다
CREATE TABLE IF NOT EXISTS files (
    path       TEXT    PRIMARY KEY,
    hash       TEXT    NOT NULL,
    kind       TEXT    NOT NULL,
    origin     TEXT    NOT NULL CHECK (origin IN ('material', 'writing')),
    size       INTEGER NOT NULL,
    mtime      INTEGER NOT NULL,
    indexed_at INTEGER NOT NULL,
    error      TEXT
);
-- 파일을 문단 묶음으로 나눈 조각. 검색 결과의 단위(쪽 번호와 함께)
CREATE TABLE IF NOT EXISTS chunks (
    id   INTEGER PRIMARY KEY,
    path TEXT    NOT NULL,
    page INTEGER,
    text TEXT    NOT NULL
);
CREATE INDEX IF NOT EXISTS chunks_path ON chunks (path);
CREATE VIRTUAL TABLE IF NOT EXISTS chunks_fts USING fts5(text, tokenize = 'trigram');

-- 가져온 세션 발화. 누가 한 말인지 섞지 않는다. uid는 원래 기록의 줄 id(다시 가져와도 한 번만)
CREATE TABLE IF NOT EXISTS turns (
    id         INTEGER PRIMARY KEY,
    source     TEXT    NOT NULL,
    session_id TEXT    NOT NULL,
    uid        TEXT    NOT NULL,
    at         INTEGER NOT NULL,
    speaker    TEXT    NOT NULL CHECK (speaker IN ('user', 'model')),
    text       TEXT    NOT NULL,
    UNIQUE (source, uid)
);
CREATE VIRTUAL TABLE IF NOT EXISTS turns_fts USING fts5(text, tokenize = 'trigram');

-- 가져온 파일. 같은 해시면 다시 읽지 않는다
CREATE TABLE IF NOT EXISTS imports (
    path        TEXT    PRIMARY KEY,
    hash        TEXT    NOT NULL,
    source      TEXT    NOT NULL,
    session_id  TEXT    NOT NULL,
    project     TEXT    NOT NULL,
    imported_at INTEGER NOT NULL
);
"#;

/// 서재 색인을 연다. 동기화 폴더가 아닌 로컬 디스크 경로를 줄 것
pub fn open_index(path: &Path) -> rusqlite::Result<Connection> {
    prepare(Connection::open(path)?)
}

pub fn open_index_in_memory() -> rusqlite::Result<Connection> {
    prepare(Connection::open_in_memory()?)
}

/// 색인 스키마 판. 색인은 다시 만들 수 있으므로 판이 오르면 자료 쪽 표를 지우고 새로 만든다
/// (가져온 대화 `turns`, `imports`는 둔다: 원래 기록이 지워졌을 수 있다)
/// 표의 모양을 바꾸는 법은 `index-3.sql`의 머리말에 있다. 빠뜨리면 시험이 알려 준다
/// 3: 옛 한글 인코딩 자료를 깨진 글자로 넣어 둔 것을 다시 읽는다
const INDEX_VERSION: i64 = 3;

fn prepare(conn: Connection) -> rusqlite::Result<Connection> {
    let v: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if v < INDEX_VERSION {
        conn.execute_batch(
            "DROP TABLE IF EXISTS docs; DROP TABLE IF EXISTS docs_fts; \
             DROP TABLE IF EXISTS files; DROP TABLE IF EXISTS chunks; DROP TABLE IF EXISTS chunks_fts;",
        )?;
    }
    conn.execute_batch(INDEX_SCHEMA)?;
    conn.execute_batch(&format!("PRAGMA user_version = {INDEX_VERSION}"))?;
    Ok(conn)
}

#[cfg(test)]
#[path = "../../store/src/shape.rs"]
mod shape;

#[cfg(test)]
mod tests {
    use super::*;

    /// 이미 쓰던 색인을 열면 새 색인과 모양이 같고, 다시 만들 수 없는 대화는 그대로다
    #[test]
    fn an_index_in_use_gets_the_shape_of_a_new_one() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(include_str!("index-3.sql")).unwrap();
        conn.execute_batch(
            "INSERT INTO turns (source, session_id, uid, at, speaker, text) VALUES ('s', 'i', 'u', 1, 'user', '말');
             INSERT INTO imports VALUES ('p', 'h', 's', 'i', 'j', 1);",
        )
        .unwrap();
        let conn = prepare(conn).unwrap();
        let now = shape::shape(&conn);
        for (name, want) in shape::shape(&open_index_in_memory().unwrap()) {
            assert_eq!(
                now.get(&name),
                Some(&want),
                "{name}: 쓰던 색인에서는 모양이 다르다. index-3.sql의 머리말을 볼 것(그 파일은 고치지 않는다)"
            );
        }
        for t in ["turns", "imports"] {
            let n: i64 = conn
                .query_row(&format!("SELECT count(*) FROM {t}"), [], |r| r.get(0))
                .unwrap();
            assert_eq!(n, 1, "{t}");
        }
    }

    #[test]
    fn init_creates_subfolders_and_keeps_files() {
        let root = std::env::temp_dir().join(format!("yeobaek-test-{}", std::process::id()));
        fs::create_dir_all(root.join("자료")).unwrap();
        fs::write(root.join("자료/원본.txt"), "원본").unwrap();

        let lib = Library::init(&root).unwrap();
        for d in DIRS {
            assert!(lib.root().join(d).is_dir());
        }
        assert_eq!(
            fs::read_to_string(root.join("자료/원본.txt")).unwrap(),
            "원본"
        );
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn korean_substring_search_works() {
        let db = open_index_in_memory().unwrap();
        db.execute(
            "INSERT INTO chunks_fts (text) VALUES (?1)",
            ["이 글은 그 원인을 위치 인코딩에서 찾는다."],
        )
        .unwrap();
        let n: i64 = db
            .query_row(
                "SELECT count(*) FROM chunks_fts WHERE chunks_fts MATCH ?1",
                ["인코딩"],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn speaker_must_be_user_or_model() {
        let db = open_index_in_memory().unwrap();
        let insert = "INSERT INTO turns (source, session_id, uid, at, speaker, text) VALUES ('cc', 's1', ?2, 0, ?1, '안녕')";
        assert!(db.execute(insert, ["user", "u1"]).is_ok());
        assert!(
            db.execute(insert, ["user", "u1"]).is_err(),
            "같은 말은 한 번만"
        );
        assert!(db.execute(insert, ["assistant", "u2"]).is_err());
    }

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("yeobaek-lib-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// 9단계 기준: 가져온 말에 비밀이 남지 않고, 누가 한 말인지 나뉘고, 다시 가져와도 한 번만 들어간다
    #[test]
    fn import_scrubs_secrets_keeps_speakers_and_is_idempotent() {
        let base = temp("import");
        let proj = base.join("projects/-home-me-논문");
        fs::create_dir_all(&proj).unwrap();
        let file = proj.join("s1.jsonl");
        fs::write(&file, claude_code::tests::sample()).unwrap();
        let lib = Library::init(base.join("서재")).unwrap();
        let mut idx = Index::in_memory().unwrap();

        let found = claude_code::scan(&base.join("projects"));
        let r = idx.import_claude_code(&lib, &found, 1);
        assert_eq!((r.sessions, r.unchanged, r.turns, r.redacted), (1, 0, 3, 1));
        assert!(r.failed.is_empty());
        let copy = lib.root().join("세션/claude-code/논문/s1.jsonl");
        let text = fs::read_to_string(&copy).unwrap();
        assert!(!text.contains("sk-ant"), "사본에 키가 없다");
        assert!(text.contains("[지움: Anthropic 키]"));
        assert!(fs::metadata(&copy).unwrap().permissions().readonly());
        assert_eq!(
            idx.search_turns("위치 인코딩").unwrap(),
            [(
                "user".to_string(),
                "서론은 위치 인코딩 이야기로 시작하자. 내 키는 [지움: Anthropic 키]".to_string()
            )]
        );
        assert_eq!(idx.search_turns("긴 문맥").unwrap()[0].0, "model");
        assert!(idx.search_turns("sk-ant").unwrap().is_empty());

        // 같은 파일: 건너뜀. 늘어난 파일: 새 말만
        let r = idx.import_claude_code(&lib, &found, 2);
        assert_eq!((r.sessions, r.unchanged), (0, 1));
        let more = r#"{"type":"user","uuid":"u9","timestamp":"2026-12-19T01:00:00Z","message":{"role":"user","content":"한 줄 더"}}"#;
        fs::write(&file, claude_code::tests::sample() + more + "\n").unwrap();
        let r = idx.import_claude_code(&lib, &found, 3);
        assert_eq!((r.sessions, r.turns), (1, 1));
        assert_eq!(idx.turn_count(claude_code::SOURCE).unwrap(), 4);
        assert!(
            fs::read_to_string(&copy).unwrap().contains("한 줄 더"),
            "읽기 전용 사본도 다시 쓴다"
        );

        // 읽지 못한 파일은 알리고 나머지는 계속
        let mut gone = found.clone();
        gone[0].path = proj.join("없음.jsonl");
        assert_eq!(idx.import_claude_code(&lib, &gone, 4).failed.len(), 1);
        fs::remove_dir_all(&base).unwrap();
    }

    /// 가져온 대화를 지우면 색인 파일과 사본 어디에도 글자가 남지 않는다. 자료와 원래 기록, 사용자가 둔 파일은 남는다
    #[test]
    fn forgetting_leaves_no_trace_and_touches_nothing_else() {
        let base = temp("forget");
        let proj = base.join("projects/-home-me-논문");
        fs::create_dir_all(&proj).unwrap();
        let file = proj.join("s1.jsonl");
        // 여러 쪽에 걸치게: 지운 자리가 파일에 남는지 본다
        let many: String = (0..400)
            .map(|i| {
                format!(
                    r#"{{"type":"user","uuid":"n{i}","timestamp":"2026-12-19T01:00:00Z","message":{{"role":"user","content":"놓친비밀 qzxsecret {i} 번째 말"}}}}"#
                ) + "\n"
            })
            .collect();
        fs::write(&file, claude_code::tests::sample() + &many).unwrap();
        let original = fs::read(&file).unwrap();
        let lib = Library::init(base.join("서재")).unwrap();
        fs::write(lib.root().join("자료/메모.txt"), "그늘 자료는 남는다").unwrap();
        let db = base.join("index.db");
        let mut idx = Index::open(&db).unwrap();
        idx.reindex(&lib, 1);
        let found = claude_code::scan(&base.join("projects"));
        idx.import_claude_code(&lib, &found, 1);
        let has = |what: &str| {
            let b = fs::read(&db).unwrap();
            b.windows(what.len()).any(|w| w == what.as_bytes())
        };
        assert!(has("qzxsecret"));
        assert!(!idx.search_turns("qzxsecret").unwrap().is_empty());
        let mine = lib.root().join("세션/claude-code/논문/내 메모.txt");
        fs::write(&mine, "내가 둔 것").unwrap();
        // 원래 기록이 있으면 다시 가져올 수 있다
        assert_eq!(idx.only_copies(claude_code::SOURCE).unwrap(), 0);

        let r = idx.forget_claude_code(Some(&lib)).unwrap();
        assert_eq!((r.sessions, r.turns, r.elsewhere), (1, 403, 0));
        assert!(r.left.is_empty() && !r.traces, "{:?}", r.left);
        assert!(!has("qzxsecret") && !has("놓친비밀") && !has("s1.jsonl"));
        assert!(idx.search_turns("qzxsecret").unwrap().is_empty());
        // 글자 색인에 세 글자 조각도 남지 않는다: 새로 만든 색인과 크기가 같다
        let size = |i: &Index| -> i64 {
            i.conn
                .query_row("SELECT sum(length(block)) FROM turns_fts_data", [], |r| {
                    r.get(0)
                })
                .unwrap()
        };
        assert_eq!(size(&idx), size(&Index::in_memory().unwrap()));
        assert!(!mine.with_file_name("s1.jsonl").exists());
        assert_eq!(fs::read_to_string(&mine).unwrap(), "내가 둔 것");
        assert_eq!(fs::read(&file).unwrap(), original);
        assert_eq!(idx.reindex(&lib, 2).unchanged, 1, "자료는 다시 읽지 않는다");
        assert_eq!(idx.search("그늘 자료", 5, None).len(), 1);
        // 두 번 눌러도 된다
        assert_eq!(
            idx.forget_claude_code(Some(&lib)).unwrap(),
            Forgotten::default()
        );

        // 지운 뒤 다시 가져오면 처음부터 다 들어온다
        assert_eq!(idx.import_claude_code(&lib, &found, 3).turns, 403);
        assert!(!idx.search_turns("qzxsecret").unwrap().is_empty());
        // 서재를 옮겼으면 사본이 다른 곳에 남았다고 알린다. 비면 폴더도 지운다
        let moved = Library::init(base.join("새 서재")).unwrap();
        fs::remove_file(&file).unwrap();
        assert_eq!(idx.only_copies(claude_code::SOURCE).unwrap(), 1);
        assert_eq!(idx.forget_claude_code(Some(&moved)).unwrap().elsewhere, 1);
        assert!(mine.with_file_name("s1.jsonl").exists());
        fs::remove_file(&mine).unwrap();
        idx.forget_claude_code(Some(&lib)).unwrap();
        assert!(!lib.root().join("세션/claude-code").exists());
        assert!(lib.root().join("세션").exists());
        drop(idx); // 윈도는 열린 파일을 지우지 못한다
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn new_doc_makes_a_folder_and_refuses_bad_titles() {
        let base = temp("newdoc");
        let lib = Library::init(&base).unwrap();
        let body = lib.new_doc(" 긴 문맥 ").unwrap();
        assert_eq!(body, base.join("글/긴 문맥/본문.txt"));
        assert_eq!(fs::read_to_string(&body).unwrap(), "");
        assert!(lib.new_doc("긴 문맥").unwrap_err().contains("같은 제목"));
        for bad in ["", "  ", "줄\n바꿈"] {
            assert!(lib.new_doc(bad).is_err(), "{bad:?}");
        }
        assert_eq!(lib.docs(), [body]);
        // 못 쓰는 글자가 든 제목도 그대로 쓴다: 폴더 하나가 생기고, 되돌리면 적은 그대로다
        for (title, folder) in [
            ("러스트는 왜 어려운가?", "러스트는 왜 어려운가？"),
            (r#"a/b\c: "d" <e>|*"#, "a／b＼c： ＂d＂ ＜e＞｜＊"),
            ("../밖", "．．／밖"),
            ("..", "．．"),
            (".NET 2.0 이야기...", "．NET 2.0 이야기．．．"),
        ] {
            let body = lib.new_doc(title).unwrap();
            assert_eq!(body, base.join("글").join(folder).join("본문.txt"));
            assert_eq!(title_of_folder(folder), title);
            assert!(lib.docs().contains(&body), "{title}");
            assert!(lib.new_doc(title).unwrap_err().contains(title));
        }
        assert_eq!(fs::read_dir(base.join("글")).unwrap().count(), 6);
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn same_bytes_same_hash() {
        assert_eq!(
            content_hash("자료".as_bytes()),
            content_hash("자료".as_bytes())
        );
        assert_ne!(content_hash(b"a"), content_hash(b"b"));
    }
}
