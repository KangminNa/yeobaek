//! 서재 검색: 자료 넣기, 색인 다시 훑기, 찾기.
//!
//! 색인하는 것: `자료/` 아래 모든 자료(형식은 [`crate::extract`]), `글/<제목>/본문.txt`(지난 글), 가져온 지난 대화(`turns`).
//! 결과에는 늘 출처를 붙인다: 자료는 경로와 쪽, 대화는 날짜와 말한 사람.
//!
//! 한국어 찾기(기획서 "서재 검색은 10단계 전 결정"):
//! - 물음을 [`yeobaek_core::keyword`]로 낱말로 나누고 끝의 조사를 뗀다("모델은" → "모델"). 그래서 "모델이"가 든 글도 찾는다.
//! - 세 글자 이상 낱말은 trigram 색인(FTS5)으로, 두 글자 낱말은 trigram이 못 찾으므로 `LIKE`로 후보를 모은다.
//! - 순위는 이 컴퓨터에서 센다: 맞은 낱말 가짓수가 먼저, 다음이 나온 횟수. 개인 서재 크기에서는 이것으로 충분하다.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use rusqlite::{OptionalExtension, params, params_from_iter};
use serde::Serialize;

use crate::claude_code::Speaker;
use crate::extract::{self, Kind};
use crate::{Index, Library, content_hash};

/// 조각 하나의 길이(글자). 문단을 이 길이까지 모은다
const CHUNK: usize = 700;
/// 낱말 하나로 모으는 후보 수
const CANDIDATES: usize = 400;

/// 자료를 넣은 결과
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Added {
    /// 서재 안 경로(`자료/...`)
    pub path: String,
    /// 같은 내용이 이미 있어서 복사하지 않았다
    pub existed: bool,
}

/// 다시 훑은 결과
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Reindexed {
    /// 새로 읽거나 다시 읽은 파일
    pub read: usize,
    pub unchanged: usize,
    /// 사라져서 색인에서 뺀 파일
    pub removed: usize,
    /// 읽지 못한 파일(경로: 까닭)
    pub failed: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HitKind {
    /// 자료 폴더의 파일
    Material,
    /// 서재의 다른 글
    Writing,
    /// 가져온 지난 대화
    Session,
}

/// 찾은 것 하나
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Hit {
    pub kind: HitKind,
    /// 자료: 파일 이름, 글: 제목, 대화: 프로젝트 이름
    pub title: String,
    /// 서재 안 경로(대화는 사본 경로). 쪽은 `page`에
    pub locator: String,
    pub page: Option<u32>,
    /// 대화: 말한 시각과 사람
    pub at_ms: Option<u64>,
    pub speaker: Option<Speaker>,
    /// 조각 전체(두뇌에 줄 때)
    pub text: String,
    /// 처음 맞은 곳 앞뒤(화면에 보일 때)
    pub snippet: String,
    pub score: u32,
}

impl Hit {
    /// 같은 곳인지 알아보는 열쇠(카드 중복 막기)
    pub fn key(&self) -> String {
        match self.page {
            Some(p) => format!("서재:{}#p{p}", self.locator),
            None => format!("서재:{}", self.locator),
        }
    }
}

/// 물음을 찾을 낱말로: 조사를 뗀 키워드 + 두 자리 이상 숫자. 겹침 없이 앞에서 8개
pub fn terms(query: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
    {
        let t = yeobaek_core::keyword::normalize(w).or_else(|| {
            (w.chars().count() >= 2 && w.chars().all(|c| c.is_ascii_digit())).then(|| w.to_string())
        });
        if let Some(t) = t
            && !out.contains(&t)
        {
            out.push(t);
        }
    }
    out.truncate(8);
    out
}

impl Library {
    /// 밖의 파일을 `자료/`로 복사해 들인다. 원본은 건드리지 않는다.
    /// 같은 내용이 이미 서재에 있으면 복사하지 않고, 같은 이름의 다른 내용이면 이름 뒤에 번호를 붙인다
    pub fn add_material(&self, index: &Index, src: &Path) -> Result<Added, String> {
        let err = |e: &dyn std::fmt::Display| format!("{}: {e}", src.display());
        if extract::kind_of(src).is_none() {
            return Err(err(
                &"아직 읽지 못하는 형식입니다(TXT, MD, CSV, HTML, PDF, DOCX)",
            ));
        }
        let bytes = fs::read(src).map_err(|e| err(&e))?;
        let hash = content_hash(&bytes);
        let existing: Option<String> = index
            .conn
            .query_row(
                "SELECT path FROM files WHERE hash = ?1 AND origin = 'material' LIMIT 1",
                [&hash],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| err(&e))?;
        if let Some(path) = existing
            && self.root.join(&path).is_file()
        {
            return Ok(Added {
                path,
                existed: true,
            });
        }
        let dir = self.root.join("자료");
        fs::create_dir_all(&dir).map_err(|e| err(&e))?;
        let name = src
            .file_name()
            .ok_or_else(|| err(&"파일 이름이 없습니다"))?;
        let mut dest = dir.join(name);
        let mut n = 2;
        while dest.exists() {
            if fs::read(&dest)
                .map(|b| content_hash(&b) == hash)
                .unwrap_or(false)
            {
                return Ok(Added {
                    path: rel(&self.root, &dest),
                    existed: true,
                });
            }
            let stem = Path::new(name)
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy();
            let ext = Path::new(name)
                .extension()
                .map(|e| format!(".{}", e.to_string_lossy()))
                .unwrap_or_default();
            dest = dir.join(format!("{stem} ({n}){ext}"));
            n += 1;
        }
        fs::write(&dest, &bytes).map_err(|e| err(&e))?;
        Ok(Added {
            path: rel(&self.root, &dest),
            existed: false,
        })
    }

    /// 색인할 파일: `자료/` 아래 읽을 수 있는 형식 전부, `글/*/본문.txt`. 점으로 시작하는 것(`.yeobaek` 등)은 건너뛴다
    fn indexable(&self) -> Vec<(PathBuf, Kind, &'static str)> {
        let mut out = Vec::new();
        let mut stack = vec![self.root.join("자료")];
        while let Some(dir) = stack.pop() {
            let Ok(it) = fs::read_dir(&dir) else { continue };
            for e in it.flatten() {
                let p = e.path();
                if e.file_name().to_string_lossy().starts_with('.') {
                    continue;
                }
                if p.is_dir() {
                    stack.push(p);
                } else if let Some(k) = extract::kind_of(&p) {
                    out.push((p, k, "material"));
                }
            }
        }
        for body in self.docs() {
            out.push((body, Kind::Text, "writing"));
        }
        out
    }
}

/// 서재 뿌리에서 본 경로(`/`로 잇는다)
impl Library {
    /// 서재 안 경로(`글/제목/본문.txt`). 서재 밖이면 `None`
    pub fn locator(&self, path: &Path) -> Option<String> {
        if path.starts_with(&self.root) {
            return Some(rel(&self.root, path));
        }
        let (root, p) = (self.root.canonicalize().ok()?, path.canonicalize().ok()?);
        p.starts_with(&root).then(|| rel(&root, &p))
    }
}

fn rel(root: &Path, p: &Path) -> String {
    p.strip_prefix(root)
        .unwrap_or(p)
        .components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// 문단을 모아 조각으로. 너무 긴 문단은 글자 수로 자른다
pub fn chunks(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for para in text.split("\n\n").map(str::trim).filter(|p| !p.is_empty()) {
        let mut para = para.to_string();
        while para.chars().count() > CHUNK * 2 {
            let cut: String = para.chars().take(CHUNK).collect();
            para = para.chars().skip(CHUNK).collect();
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            out.push(cut);
        }
        if !cur.is_empty() && cur.chars().count() + para.chars().count() > CHUNK {
            out.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push_str("\n\n");
        }
        cur.push_str(&para);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

impl Index {
    /// 서재를 다시 훑는다. 크기·고친 시각이 같은 파일은 읽지 않고, 내용이 같으면 다시 뽑지 않는다
    pub fn reindex(&mut self, lib: &Library, now_ms: u64) -> Reindexed {
        let mut out = Reindexed::default();
        let mut seen: HashSet<String> = HashSet::new();
        for (path, kind, origin) in lib.indexable() {
            let key = rel(&lib.root, &path);
            seen.insert(key.clone());
            match self.index_file(&path, &key, kind, origin, now_ms) {
                Ok(true) => out.read += 1,
                Ok(false) => out.unchanged += 1,
                Err(e) => out.failed.push(format!("{key}: {e}")),
            }
        }
        let known: Vec<String> = self
            .conn
            .prepare("SELECT path FROM files")
            .and_then(|mut st| st.query_map([], |r| r.get(0))?.collect())
            .unwrap_or_default();
        for k in known.into_iter().filter(|k| !seen.contains(k)) {
            if self.forget(&k).is_ok() {
                out.removed += 1;
            }
        }
        out
    }

    fn forget(&mut self, key: &str) -> rusqlite::Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "DELETE FROM chunks_fts WHERE rowid IN (SELECT id FROM chunks WHERE path = ?1)",
            [key],
        )?;
        tx.execute("DELETE FROM chunks WHERE path = ?1", [key])?;
        tx.execute("DELETE FROM files WHERE path = ?1", [key])?;
        tx.commit()
    }

    /// 파일 하나. 다시 뽑았으면 `true`
    fn index_file(
        &mut self,
        path: &Path,
        key: &str,
        kind: Kind,
        origin: &str,
        now_ms: u64,
    ) -> Result<bool, String> {
        let meta = fs::metadata(path).map_err(|e| e.to_string())?;
        let size = meta.len() as i64;
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let before: Option<(String, i64, i64, Option<String>)> = self
            .conn
            .query_row(
                "SELECT hash, size, mtime, error FROM files WHERE path = ?1",
                [key],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        if let Some((_, s, m, err)) = &before
            && *s == size
            && *m == mtime
        {
            return match err {
                Some(e) => Err(e.clone()),
                None => Ok(false),
            };
        }
        let bytes = fs::read(path).map_err(|e| e.to_string())?;
        let hash = content_hash(&bytes);
        if let Some((h, _, _, None)) = &before
            && *h == hash
        {
            self.conn
                .execute(
                    "UPDATE files SET size = ?2, mtime = ?3 WHERE path = ?1",
                    params![key, size, mtime],
                )
                .map_err(|e| e.to_string())?;
            return Ok(false);
        }
        let pages = extract::extract(kind, &bytes);
        self.forget(key).map_err(|e| e.to_string())?;
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        let error = pages.as_ref().err().cloned();
        tx.execute(
            "INSERT INTO files (path, hash, kind, origin, size, mtime, indexed_at, error) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![key, hash, kind.as_str(), origin, size, mtime, now_ms as i64, error],
        )
        .map_err(|e| e.to_string())?;
        for page in pages.as_deref().unwrap_or_default() {
            for c in chunks(&page.text) {
                tx.execute(
                    "INSERT INTO chunks (path, page, text) VALUES (?1, ?2, ?3)",
                    params![key, page.page, c],
                )
                .map_err(|e| e.to_string())?;
                tx.execute(
                    "INSERT INTO chunks_fts (rowid, text) VALUES (last_insert_rowid(), ?1)",
                    [&c],
                )
                .map_err(|e| e.to_string())?;
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        match error {
            Some(e) => Err(e),
            None => Ok(true),
        }
    }

    /// 서재에서 찾는다. `exclude`(서재 안 경로, 지금 쓰는 글)는 빼고, 점수 순으로 `limit`개
    pub fn search(&self, query: &str, limit: usize, exclude: Option<&str>) -> Vec<Hit> {
        let terms = terms(query);
        if terms.is_empty() || limit == 0 {
            return Vec::new();
        }
        let mut hits: Vec<Hit> = Vec::new();
        for (id, path, page, text) in self.candidates(
            "chunks",
            "chunks_fts",
            "id, path, page, text",
            &terms,
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<u32>>(2)?,
                    r.get::<_, String>(3)?,
                ))
            },
        ) {
            let _ = id;
            if Some(path.as_str()) == exclude {
                continue;
            }
            let Some(score) = score(&text, &terms) else {
                continue;
            };
            let writing = path.starts_with("글/");
            let title = if writing {
                path.split('/').nth(1).unwrap_or(&path).to_string()
            } else {
                Path::new(&path)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.clone())
            };
            hits.push(Hit {
                kind: if writing {
                    HitKind::Writing
                } else {
                    HitKind::Material
                },
                title,
                snippet: snippet(&text, &terms),
                locator: path,
                page,
                at_ms: None,
                speaker: None,
                text,
                score,
            });
        }
        let sessions = self.candidates(
            "turns t LEFT JOIN imports i ON i.session_id = t.session_id AND i.source = t.source",
            "turns_fts",
            "t.id, t.source, t.session_id, t.uid, t.at, t.speaker, t.text, i.project",
            &terms,
            |r| {
                Ok((
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, Option<String>>(7)?,
                ))
            },
        );
        for (source, session, uid, at, speaker, text, project) in sessions {
            let Some(score) = score(&text, &terms) else {
                continue;
            };
            let project = project.unwrap_or_else(|| "지난 대화".into());
            hits.push(Hit {
                kind: HitKind::Session,
                locator: format!("세션/{source}/{project}/{session}.jsonl#{uid}"),
                title: project,
                page: None,
                at_ms: Some(at.max(0) as u64),
                speaker: Some(if speaker == "user" {
                    Speaker::User
                } else {
                    Speaker::Model
                }),
                snippet: snippet(&text, &terms),
                text,
                score,
            });
        }
        // 점수 → 자료 → 글 → 대화(같은 점수면 원본 자료를 먼저) → 최근 대화
        hits.sort_by(|a, b| {
            b.score
                .cmp(&a.score)
                .then((a.kind as u8).cmp(&(b.kind as u8)))
                .then(b.at_ms.cmp(&a.at_ms))
        });
        hits.truncate(limit);
        hits
    }

    /// 낱말 하나라도 든 행(세 글자 이상은 trigram, 두 글자는 LIKE)
    fn candidates<T>(
        &self,
        table: &str,
        fts: &str,
        cols: &str,
        terms: &[String],
        row: impl Fn(&rusqlite::Row) -> rusqlite::Result<T>,
    ) -> Vec<T> {
        let id = cols.split(',').next().unwrap_or("id").trim();
        let text = id.replace("id", "text");
        let long: Vec<String> = terms
            .iter()
            .filter(|t| t.chars().count() >= 3)
            .map(|t| format!("\"{}\"", t.replace('"', "\"\"")))
            .collect();
        let short: Vec<String> = terms
            .iter()
            .filter(|t| t.chars().count() < 3)
            .map(|t| format!("%{}%", t.replace(['%', '_'], "")))
            .collect();
        let mut conds = Vec::new();
        let mut args: Vec<String> = Vec::new();
        if !long.is_empty() {
            conds.push(format!(
                "{id} IN (SELECT rowid FROM {fts} WHERE {fts} MATCH ?)"
            ));
            args.push(long.join(" OR "));
        }
        for s in short {
            conds.push(format!("{text} LIKE ?"));
            args.push(s);
        }
        let sql = format!(
            "SELECT {cols} FROM {table} WHERE {} LIMIT {CANDIDATES}",
            conds.join(" OR ")
        );
        self.conn
            .prepare(&sql)
            .and_then(|mut st| st.query_map(params_from_iter(args.iter()), &row)?.collect())
            .unwrap_or_default()
    }

    /// 색인한 자료 수(자료, 글)
    pub fn file_counts(&self) -> (usize, usize) {
        let n = |origin: &str| {
            self.conn
                .query_row(
                    "SELECT count(*) FROM files WHERE origin = ?1 AND error IS NULL",
                    [origin],
                    |r| r.get::<_, i64>(0),
                )
                .unwrap_or(0) as usize
        };
        (n("material"), n("writing"))
    }
}

/// 맞은 낱말 가짓수 × 10 + 나온 횟수(낱말마다 5번까지). 하나도 안 맞으면 `None`
fn score(text: &str, terms: &[String]) -> Option<u32> {
    let lower = text.to_lowercase();
    let (mut kinds, mut times) = (0u32, 0u32);
    for t in terms {
        let n = lower.matches(t.as_str()).count() as u32;
        if n > 0 {
            kinds += 1;
            times += n.min(5);
        }
    }
    (kinds > 0).then_some(kinds * 10 + times)
}

/// 처음 맞은 곳 앞 60자, 뒤 160자
fn snippet(text: &str, terms: &[String]) -> String {
    let flat = yeobaek_core::text::one_line(text);
    let lower = flat.to_lowercase();
    let at = terms
        .iter()
        .filter_map(|t| lower.find(t.as_str()))
        .min()
        .unwrap_or(0);
    // 소문자로 바꿔도 바이트 위치가 같은 글(한글, ASCII)이 대부분이다. 다르면 앞에서부터 보인다
    let at = if flat.is_char_boundary(at) { at } else { 0 };
    let start_chars = flat[..at].chars().count().saturating_sub(60);
    let body: String = flat.chars().skip(start_chars).take(220).collect();
    let mut s = String::new();
    if start_chars > 0 {
        s.push('…');
    }
    s.push_str(&body);
    if start_chars + 220 < flat.chars().count() {
        s.push('…');
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extract::tests::{tiny_docx, tiny_pdf};

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("yeobaek-search-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn terms_strip_particles_and_keep_numbers() {
        assert_eq!(
            terms("모델은 긴 문맥을 2023년에 어떻게?"),
            ["모델", "문맥", "2023년"].map(String::from)
        );
        assert_eq!(
            terms("Lost in the Middle 2023"),
            ["lost", "middle", "2023"].map(String::from)
        );
        assert!(terms("그 이 a").is_empty());
    }

    #[test]
    fn old_korean_csv_is_found_and_unreadable_files_are_reported() {
        let root = temp("cp949");
        let lib = Library::init(&root).unwrap();
        // 시도,인구\n서울,9386034
        let csv = b"\xbd\xc3\xb5\xb5,\xc0\xce\xb1\xb8\n\xbc\xad\xbf\xef,9386034\n";
        fs::write(root.join("자료/인구.csv"), csv).unwrap();
        fs::write(root.join("자료/모름.txt"), b"caf\xe9 au lait").unwrap();
        let mut ix = Index::in_memory().unwrap();
        let r = ix.reindex(&lib, 1);
        assert_eq!(r.failed.len(), 1, "{r:?}");
        assert!(r.failed[0].contains("모름.txt") && r.failed[0].contains("UTF-8"));
        let hits = ix.search("서울", 5, None);
        assert!(hits[0].snippet.contains("서울,9386034"), "{hits:?}");
        assert_eq!(
            fs::read(root.join("자료/인구.csv")).unwrap(),
            csv,
            "원본은 그대로"
        );
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn chunks_gather_paragraphs_and_cut_long_ones() {
        let c = chunks("첫 문단.\n\n둘째 문단.\n\n\n셋째");
        assert_eq!(c, ["첫 문단.\n\n둘째 문단.\n\n셋째"]);
        let long = "가".repeat(CHUNK * 3);
        let c = chunks(&format!("앞\n\n{long}"));
        assert_eq!(c.len(), 3);
        assert_eq!(
            c.iter().map(|s| s.chars().count()).sum::<usize>(),
            1 + CHUNK * 3
        );
    }

    /// 10단계 기준(서재 검색): 자료·글·지난 대화를 한 번에 찾고 출처(경로와 쪽, 날짜와 말한 사람)를 붙인다
    #[test]
    fn finds_materials_writings_and_sessions_with_sources() {
        let base = temp("all");
        let lib = Library::init(base.join("서재")).unwrap();
        let mut idx = Index::in_memory().unwrap();

        // 밖의 자료를 들인다: 복사, 같은 내용은 한 번, 같은 이름 다른 내용은 번호
        let outside = base.join("받은 파일");
        fs::create_dir_all(&outside).unwrap();
        fs::write(
            outside.join("노트.md"),
            "모델이 긴 문맥의 가운데를 놓친다.\n\n위치 인코딩 탓이라는 설명이 있다.",
        )
        .unwrap();
        fs::write(
            outside.join("paper.pdf"),
            tiny_pdf(&["Introduction", "Lost in the middle of long contexts"]),
        )
        .unwrap();
        fs::write(
            outside.join("보고서.docx"),
            tiny_docx(&["실험 결과 정확도는 63%였다", "모델 크기와 상관없다"]),
        )
        .unwrap();
        let a = lib.add_material(&idx, &outside.join("노트.md")).unwrap();
        assert_eq!(
            a,
            Added {
                path: "자료/노트.md".into(),
                existed: false
            }
        );
        lib.add_material(&idx, &outside.join("paper.pdf")).unwrap();
        lib.add_material(&idx, &outside.join("보고서.docx"))
            .unwrap();
        assert!(lib.add_material(&idx, &base.join("없음.png")).is_err());
        let r = idx.reindex(&lib, 1);
        assert_eq!((r.read, r.unchanged, r.removed), (3, 0, 0), "{r:?}");
        assert!(
            lib.add_material(&idx, &outside.join("노트.md"))
                .unwrap()
                .existed,
            "같은 내용은 한 번만"
        );
        fs::write(outside.join("노트.md"), "다른 내용").unwrap();
        assert_eq!(
            lib.add_material(&idx, &outside.join("노트.md"))
                .unwrap()
                .path,
            "자료/노트 (2).md"
        );
        assert_eq!(
            fs::read_to_string(outside.join("노트.md")).unwrap(),
            "다른 내용",
            "원본은 그대로"
        );

        // 지난 글과 지금 글
        let now = lib.new_doc("지금 글").unwrap();
        fs::write(&now, "모델 이야기를 쓰는 중").unwrap();
        let old = lib.new_doc("지난 글").unwrap();
        fs::write(&old, "작년에는 모델의 기억을 다뤘다.").unwrap();

        // 지난 대화
        let cc = base.join("projects/-x-논문");
        fs::create_dir_all(&cc).unwrap();
        fs::write(cc.join("s1.jsonl"), crate::claude_code::tests::sample()).unwrap();
        idx.import_claude_code(&lib, &crate::claude_code::scan(&base.join("projects")), 1);

        let r = idx.reindex(&lib, 2);
        assert_eq!((r.read, r.unchanged), (3, 3), "{r:?}");
        assert_eq!(idx.file_counts(), (4, 2));

        // 두 글자 낱말("모델"), 조사가 다른 꼴("모델은" → 모델이·모델의도)
        let hits = idx.search("모델은", 10, Some("글/지금 글/본문.txt"));
        let kinds: Vec<(HitKind, &str)> = hits.iter().map(|h| (h.kind, h.title.as_str())).collect();
        assert!(kinds.contains(&(HitKind::Material, "노트.md")), "{kinds:?}");
        assert!(
            kinds.contains(&(HitKind::Material, "보고서.docx")),
            "{kinds:?}"
        );
        assert!(kinds.contains(&(HitKind::Writing, "지난 글")), "{kinds:?}");
        assert!(
            !kinds.iter().any(|(_, t)| *t == "지금 글"),
            "지금 쓰는 글은 뺀다"
        );

        // PDF는 쪽 번호, 영어는 대소문자 무관
        let hits = idx.search("LOST middle", 5, None);
        assert_eq!(
            (hits[0].title.as_str(), hits[0].page),
            ("paper.pdf", Some(2))
        );
        assert_eq!(hits[0].key(), "서재:자료/paper.pdf#p2");

        // 지난 대화: 말한 사람과 시각, 사본 경로
        let hits = idx.search("위치 인코딩", 10, None);
        let s = hits.iter().find(|h| h.kind == HitKind::Session).unwrap();
        assert_eq!(s.speaker, Some(Speaker::User));
        assert_eq!(s.at_ms, Some(1_797_555_600_000));
        assert_eq!(s.title, "논문");
        assert!(
            s.locator.starts_with("세션/claude-code/논문/s1.jsonl#u1"),
            "{}",
            s.locator
        );
        assert!(!s.text.contains("sk-ant"), "가져올 때 지운 글로 찾는다");
        // 두 낱말 다 맞은 것이 한 낱말만 맞은 것보다 앞
        assert!(hits[0].score >= 20, "{:?}", hits[0]);

        // 수치도 찾는다
        assert_eq!(idx.search("63%", 3, None)[0].title, "보고서.docx");

        // 지운 파일은 색인에서 빠진다
        fs::remove_file(lib.root().join("자료/보고서.docx")).unwrap();
        assert_eq!(idx.reindex(&lib, 3).removed, 1);
        assert!(idx.search("정확도", 3, None).is_empty());
        assert!(idx.search("", 3, None).is_empty());
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn broken_files_are_reported_once_and_do_not_stop_the_rest() {
        let base = temp("broken");
        let lib = Library::init(&base).unwrap();
        let mut idx = Index::in_memory().unwrap();
        fs::write(lib.root().join("자료/깨짐.pdf"), b"%PDF-1.4 garbage").unwrap();
        fs::write(lib.root().join("자료/좋음.txt"), "멀쩡한 자료").unwrap();
        fs::create_dir_all(lib.root().join("자료/.숨김")).unwrap();
        fs::write(lib.root().join("자료/.숨김/x.txt"), "숨은 자료").unwrap();
        let r = idx.reindex(&lib, 1);
        assert_eq!((r.read, r.failed.len()), (1, 1), "{r:?}");
        assert!(r.failed[0].starts_with("자료/깨짐.pdf"));
        assert_eq!(idx.search("멀쩡한", 3, None).len(), 1);
        assert!(
            idx.search("숨은", 3, None).is_empty(),
            "점으로 시작하는 폴더는 건너뛴다"
        );
        // 바뀌지 않은 깨진 파일은 다시 읽지 않지만 계속 알린다
        let r = idx.reindex(&lib, 2);
        assert_eq!((r.read, r.unchanged, r.failed.len()), (0, 1, 1), "{r:?}");
        fs::remove_dir_all(&base).unwrap();
    }
}
