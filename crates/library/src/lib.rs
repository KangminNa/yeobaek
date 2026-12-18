//! 서재. 사용자가 고른 폴더 하나에 글, 자료, 가져온 세션이 쌓인다.
//! 원본은 옮기거나 이름을 바꾸지 않는다. 색인 DB는 뿌리 밖(앱 데이터 폴더)에 둔다.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rusqlite::Connection;

/// 뿌리 아래 폴더
pub const DIRS: [&str; 3] = ["글", "자료", "세션"];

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
}

/// 같은 내용을 알아보는 해시(blake3)
pub fn content_hash(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

// docs_fts는 trigram 토크나이저를 쓴다. 기본(unicode61)은 공백으로 자르므로
// "인코딩에서"에서 "인코딩"을 못 찾는다. trigram은 세 글자 미만 검색어를 못 쓰니
// 두 글자 낱말("모델")은 따로 처리해야 한다(6단계에서 결정).
const INDEX_SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS docs (
    hash         TEXT    PRIMARY KEY,
    path         TEXT    NOT NULL,
    origin_path  TEXT,
    kind         TEXT    NOT NULL,
    added_at     INTEGER NOT NULL,
    extracted_at INTEGER
);
CREATE VIRTUAL TABLE IF NOT EXISTS docs_fts USING fts5(text, title, tokenize = 'trigram');

-- 가져온 세션 발화. 누가 한 말인지 섞지 않는다
CREATE TABLE IF NOT EXISTS turns (
    id         INTEGER PRIMARY KEY,
    source     TEXT    NOT NULL,
    session_id TEXT    NOT NULL,
    at         INTEGER NOT NULL,
    speaker    TEXT    NOT NULL CHECK (speaker IN ('user', 'model')),
    text       TEXT    NOT NULL
);
"#;

/// 서재 색인을 연다. 동기화 폴더가 아닌 로컬 디스크 경로를 줄 것
pub fn open_index(path: &Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open(path)?;
    conn.execute_batch(INDEX_SCHEMA)?;
    Ok(conn)
}

pub fn open_index_in_memory() -> rusqlite::Result<Connection> {
    let conn = Connection::open_in_memory()?;
    conn.execute_batch(INDEX_SCHEMA)?;
    Ok(conn)
}

#[cfg(test)]
mod tests {
    use super::*;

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
            "INSERT INTO docs_fts (text, title) VALUES (?1, ?2)",
            ["이 글은 그 원인을 위치 인코딩에서 찾는다.", "초안"],
        )
        .unwrap();
        let n: i64 = db
            .query_row(
                "SELECT count(*) FROM docs_fts WHERE docs_fts MATCH ?1",
                ["인코딩"],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn speaker_must_be_user_or_model() {
        let db = open_index_in_memory().unwrap();
        let insert = "INSERT INTO turns (source, session_id, at, speaker, text) VALUES ('cc', 's1', 0, ?1, '안녕')";
        assert!(db.execute(insert, ["user"]).is_ok());
        assert!(db.execute(insert, ["assistant"]).is_err());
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
