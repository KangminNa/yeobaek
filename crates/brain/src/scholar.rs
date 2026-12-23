//! 학술 색인(2등급): 논문 주소 알아보기, 찾기, 검증.
//!
//! - 색인은 Crossref(DOI)와 arXiv다. 둘 다 키 없이 쓴다. OpenAlex는 2026년 2월부터 키가 있어야 해서 아직 넣지 않았다.
//! - 주소가 논문을 가리키면(`doi.org/…`, 출판사 `/doi/10.…`, `arxiv.org/abs/…`) 색인에 물어 다음을 확인한다:
//!   1. DOI나 arXiv 번호가 실제로 있는가
//!   2. 철회된 논문이 아닌가(Crossref의 철회·취소 공지, arXiv 저자 철회)
//!   3. 인용 구절이 초록(또는 제목)에 있는가. 없으면 그 주소의 원문 쪽을 열어 찾는다([`Verifier`])
//! - 통과하면 출처 제목을 색인의 제목으로 바꾼다(두뇌가 지은 제목을 믿지 않는다).
//! - 논문이 아닌 주소는 그대로 [`Verifier`](링크, 구절)로 확인한다.
//!
//! 색인에는 사용자의 글을 보내지 않는다. 두뇌가 정한 검색어와 논문 번호만 간다.

use std::collections::HashMap;
use std::io::Read;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use regex::Regex;
use reqwest::Url;
use reqwest::blocking::Client;
use serde::Serialize;
use serde_json::Value;

use crate::sources::{self, Call, Registry};
use crate::verify::{Verifier, comparable, html_text};
use crate::{BrainError, Confirmed, SourceCheck};

const TIMEOUT: Duration = Duration::from_secs(15);
const MAX_BYTES: u64 = 4 * 1024 * 1024;
/// 두뇌에게 돌려주는 초록 길이
const ABSTRACT_CHARS: usize = 1_500;

pub const CROSSREF: &str = "https://api.crossref.org";
pub const ARXIV: &str = "https://export.arxiv.org";
/// 색인이 정한 간격: Crossref 공개 풀은 1초에 5번(동시에 하나), arXiv API는 3초에 한 번
const CROSSREF_GAP: Duration = Duration::from_millis(250);
const ARXIV_GAP: Duration = Duration::from_secs(3);
/// 429(너무 잦음)면 한 번만 다시 묻는다. 기다림은 `Retry-After`를 따르되 이만큼까지
const MAX_RETRY_WAIT: Duration = Duration::from_secs(5);

/// 논문 번호
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum PaperId {
    /// 소문자 DOI(`10.1162/tacl_a_00638`)
    Doi(String),
    /// 판 번호를 뗀 arXiv 번호(`2307.03172`, `hep-th/9901001`)
    Arxiv(String),
}

impl PaperId {
    /// 같은 논문인지 비교할 꼴
    pub fn key(&self) -> String {
        match self {
            Self::Doi(d) => format!("doi:{d}"),
            Self::Arxiv(a) => format!("arxiv:{a}"),
        }
    }

    /// 사람이 여는 주소
    pub fn url(&self) -> String {
        match self {
            Self::Doi(d) => format!("https://doi.org/{d}"),
            Self::Arxiv(a) => format!("https://arxiv.org/abs/{a}"),
        }
    }
}

fn arxiv_re() -> &'static Regex {
    static RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)^(\d{4}\.\d{4,5}|[a-z][a-z.\-]+/\d{7})(v\d+)?$").expect("정규식")
    })
}

fn doi_re() -> &'static Regex {
    static RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^10\.\d{4,9}/\S+$").expect("정규식"))
}

fn arxiv_id(s: &str) -> Option<PaperId> {
    let s = s.trim().trim_end_matches(".pdf").trim_end_matches('/');
    let c = arxiv_re().captures(s)?;
    Some(PaperId::Arxiv(c[1].to_ascii_lowercase()))
}

fn doi_id(s: &str) -> Option<PaperId> {
    let s = s.trim().trim_end_matches(['.', ',', ';', ')']);
    if !doi_re().is_match(s) {
        return None;
    }
    let d = s.to_ascii_lowercase();
    // arXiv가 단 DOI(DataCite)는 arXiv에 묻는다
    if let Some(a) = d.strip_prefix("10.48550/arxiv.") {
        return arxiv_id(a);
    }
    Some(PaperId::Doi(d))
}

/// 주소나 글에서 논문 번호를 알아본다. 논문 주소가 아니면 `None`
pub fn paper_id(s: &str) -> Option<PaperId> {
    let s = s.trim();
    if let Some(r) = s
        .strip_prefix("arXiv:")
        .or_else(|| s.strip_prefix("arxiv:"))
    {
        return arxiv_id(r);
    }
    if let Some(r) = s.strip_prefix("doi:").or_else(|| s.strip_prefix("DOI:")) {
        return doi_id(r);
    }
    if s.starts_with("10.") {
        return doi_id(s);
    }
    let url = Url::parse(s).ok()?;
    let host = url.host_str()?.to_ascii_lowercase();
    let path: String = url
        .path_segments()?
        .map(percent_decode)
        .collect::<Vec<_>>()
        .join("/");
    if host == "doi.org" || host == "dx.doi.org" || host == "www.doi.org" {
        return doi_id(&path);
    }
    if host == "arxiv.org" || host == "www.arxiv.org" || host == "export.arxiv.org" {
        let rest = path
            .strip_prefix("abs/")
            .or_else(|| path.strip_prefix("pdf/"))?;
        return arxiv_id(rest);
    }
    // 출판사 쪽: …/doi/10.1145/…, …/doi/abs/10.…, …/doi/full/10.…
    let segs: Vec<&str> = path.split('/').collect();
    let at = segs.iter().position(|p| *p == "doi")?;
    let mut rest = &segs[at + 1..];
    while let Some(first) = rest.first()
        && matches!(*first, "abs" | "full" | "pdf" | "epdf" | "reader" | "book")
    {
        rest = &rest[1..];
    }
    doi_id(&rest.join("/"))
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(b) = u8::from_str_radix(&s[i + 1..i + 3], 16)
        {
            out.push(b);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// 색인이 아는 논문
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Paper {
    pub id: PaperId,
    pub title: String,
    pub year: Option<i32>,
    /// 학술지·학회 이름
    pub venue: Option<String>,
    /// 앞 세 사람
    pub authors: Vec<String>,
    #[serde(rename = "abstract")]
    pub abstract_text: String,
    /// 철회·취소되었으면 그 까닭
    pub retracted: Option<String>,
}

impl Paper {
    pub fn url(&self) -> String {
        self.id.url()
    }

    /// 출처 제목: "제목 (2023, 학술지)"
    pub fn label(&self) -> String {
        let mut meta: Vec<String> = Vec::new();
        if let Some(y) = self.year {
            meta.push(y.to_string());
        }
        if let Some(v) = &self.venue {
            meta.push(v.clone());
        }
        if meta.is_empty() {
            self.title.clone()
        } else {
            format!("{} ({})", self.title, meta.join(", "))
        }
    }
}

/// 학술 색인. 진짜는 [`Indexes`](Crossref + arXiv)
pub trait Scholar: Send + Sync {
    /// 번호로 찾는다. 없으면 `Ok(None)`, 색인에 묻지 못했으면 `Err`
    fn lookup(&self, id: &PaperId) -> Result<Option<Paper>, String>;
    /// 검색어로 찾는다. 철회된 논문은 빼고 많아야 `n`편
    fn search(&self, query: &str, n: usize) -> Result<Vec<Paper>, String>;
    /// 지금 찾을 수 있는 색인이 하나라도 있나(모두 껐거나 오늘 횟수를 다 썼으면 `false`)
    fn ready(&self) -> bool {
        true
    }
}

/// 429: 이만큼 기다리라는 답
struct Busy(Duration);

/// Crossref + arXiv
pub struct Indexes {
    client: Client,
    crossref: String,
    arxiv: String,
    /// 색인마다 다음에 물어도 되는 때. 같은 색인 주소면 앱 안의 모든 `Indexes`가 함께 쓴다
    /// (두뇌의 학술 검색과 출처 확인이 따로 만든 것이라도 같은 색인을 한꺼번에 두드리지 않게)
    crossref_next: Arc<Mutex<Instant>>,
    arxiv_next: Arc<Mutex<Instant>>,
    /// 켜고 끄기, 하루 횟수, 장부
    sources: Arc<Registry>,
}

/// 색인 주소 → 다음에 물어도 되는 때
fn gate(base: &str) -> Arc<Mutex<Instant>> {
    static GATES: std::sync::OnceLock<Mutex<HashMap<String, Arc<Mutex<Instant>>>>> =
        std::sync::OnceLock::new();
    let mut gates = GATES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    gates
        .entry(base.to_string())
        .or_insert_with(|| Arc::new(Mutex::new(Instant::now())))
        .clone()
}

impl Indexes {
    pub fn new() -> Result<Self, BrainError> {
        Self::with(CROSSREF, ARXIV, sources::shared())
    }

    /// 다른 주소의 색인(시험용 가짜 서버). 설정과 장부도 따로다
    pub fn at(crossref: &str, arxiv: &str) -> Result<Self, BrainError> {
        Self::with(crossref, arxiv, Arc::default())
    }

    fn with(crossref: &str, arxiv: &str, sources: Arc<Registry>) -> Result<Self, BrainError> {
        let client = Client::builder()
            .timeout(TIMEOUT)
            .user_agent(concat!("yeobaek-scholar/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| BrainError::Unavailable(e.to_string()))?;
        Ok(Self {
            client,
            crossref: crossref.trim_end_matches('/').into(),
            arxiv: arxiv.trim_end_matches('/').into(),
            crossref_next: gate(crossref.trim_end_matches('/')),
            arxiv_next: gate(arxiv.trim_end_matches('/')),
            sources,
        })
    }

    /// 색인이 정한 간격을 지켜 묻는다(잠금이 곧 "한 번에 하나"). 429면 한 번 기다렸다 다시 묻는다.
    /// 본문을 돌려준다. 404는 `Ok(None)`
    fn get(&self, url: Url) -> Result<Option<String>, String> {
        let arxiv = self.arxiv != self.crossref && url.as_str().starts_with(&self.arxiv);
        let (next, gap) = if arxiv {
            (&self.arxiv_next, ARXIV_GAP)
        } else {
            (&self.crossref_next, CROSSREF_GAP)
        };
        let mut next = next.lock().map_err(|_| "색인 잠금".to_string())?;
        let mut retried = false;
        loop {
            let now = Instant::now();
            if *next > now {
                std::thread::sleep(*next - now);
            }
            let result = self.get_once(url.clone());
            *next = Instant::now() + gap;
            match result {
                Err(Busy(wait)) if !retried => {
                    retried = true;
                    *next = Instant::now() + wait.min(MAX_RETRY_WAIT).max(gap);
                }
                Err(Busy(_)) => return Err("색인이 바쁩니다(HTTP 429)".into()),
                Ok(r) => return r,
            }
        }
    }

    fn get_once(&self, url: Url) -> Result<Result<Option<String>, String>, Busy> {
        let resp = match self.client.get(url).send() {
            Ok(r) => r,
            Err(e) if e.is_timeout() => return Ok(Err("시간 초과".into())),
            Err(_) => return Ok(Err("연결 실패".into())),
        };
        let status = resp.status();
        if status.as_u16() == 429 {
            let wait = resp
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.trim().parse::<u64>().ok())
                .map(Duration::from_secs)
                .unwrap_or(Duration::from_secs(1));
            return Err(Busy(wait));
        }
        if status.as_u16() == 404 {
            return Ok(Ok(None));
        }
        if !status.is_success() {
            return Ok(Err(format!("HTTP {}", status.as_u16())));
        }
        let mut body = Vec::new();
        if resp.take(MAX_BYTES).read_to_end(&mut body).is_err() {
            return Ok(Err("답을 끝까지 받지 못했습니다".into()));
        }
        Ok(Ok(Some(String::from_utf8_lossy(&body).into_owned())))
    }

    fn crossref_url(&self, path: &str) -> Result<Url, String> {
        Url::parse(&format!("{}{path}", self.crossref)).map_err(|e| e.to_string())
    }

    fn arxiv_url(&self) -> Result<Url, String> {
        Url::parse(&format!("{}/api/query", self.arxiv)).map_err(|e| e.to_string())
    }

    fn crossref_lookup(&self, doi: &str) -> Result<Option<Paper>, String> {
        let mut url = self.crossref_url("/works/")?;
        url.path_segments_mut()
            .map_err(|_| "주소".to_string())?
            .pop_if_empty()
            .push(doi);
        let Some(body) = self.get(url).map_err(|e| format!("Crossref: {e}"))? else {
            return Ok(None);
        };
        let v: Value = serde_json::from_str(&body).map_err(|_| "Crossref: 답을 읽지 못했습니다")?;
        Ok(crossref_paper(&v["message"]))
    }

    fn crossref_search(&self, query: &str, n: usize) -> Result<Vec<Paper>, String> {
        let mut url = self.crossref_url("/works")?;
        url.query_pairs_mut()
            .append_pair("query.bibliographic", query)
            .append_pair("rows", &(n * 2).to_string());
        let body = self
            .get(url)
            .map_err(|e| format!("Crossref: {e}"))?
            .unwrap_or_default();
        let v: Value = serde_json::from_str(&body).map_err(|_| "Crossref: 답을 읽지 못했습니다")?;
        Ok(v["message"]["items"]
            .as_array()
            .map(|items| items.iter().filter_map(crossref_paper).collect())
            .unwrap_or_default())
    }

    fn arxiv_query(&self, pairs: &[(&str, &str)]) -> Result<Vec<Paper>, String> {
        let mut url = self.arxiv_url()?;
        {
            let mut q = url.query_pairs_mut();
            for (k, v) in pairs {
                q.append_pair(k, v);
            }
        }
        let body = self
            .get(url)
            .map_err(|e| format!("arXiv: {e}"))?
            .unwrap_or_default();
        Ok(arxiv_papers(&body))
    }
}

/// 자료원 하나에 늘 있는 논문을 물어 연결을 확인한다. 꺼 두었으면 묻지 않는다
pub fn probe(id: &str) -> Result<(), String> {
    let paper = match id {
        sources::CROSSREF => PaperId::Doi("10.1038/nature14539".into()),
        sources::ARXIV => PaperId::Arxiv("1706.03762".into()),
        _ => return Err("모르는 자료원입니다".into()),
    };
    let found = Indexes::new().map_err(|e| e.to_string())?.lookup(&paper)?;
    found
        .map(|_| ())
        .ok_or_else(|| "답은 왔지만 있어야 할 논문이 없습니다".into())
}

impl Scholar for Indexes {
    fn lookup(&self, id: &PaperId) -> Result<Option<Paper>, String> {
        match id {
            PaperId::Doi(d) => self
                .sources
                .call(sources::CROSSREF, Call::Lookup, || self.crossref_lookup(d)),
            PaperId::Arxiv(a) => self.sources.call(sources::ARXIV, Call::Lookup, || {
                Ok(self
                    .arxiv_query(&[("id_list", a.as_str())])?
                    .into_iter()
                    .find(|p| &p.id == id))
            }),
        }
    }

    fn ready(&self) -> bool {
        [sources::CROSSREF, sources::ARXIV]
            .iter()
            .any(|id| self.sources.allow(id, Call::Search).is_ok())
    }

    fn search(&self, query: &str, n: usize) -> Result<Vec<Paper>, String> {
        let q = search_terms(query);
        let q = q.as_str();
        if q.is_empty() {
            return Err("검색어가 비었습니다".into());
        }
        let crossref = self.sources.call(sources::CROSSREF, Call::Search, || {
            self.crossref_search(q, n)
        });
        let words: Vec<String> = arxiv_words(q).iter().map(|w| format!("all:{w}")).collect();
        let n_str = n.to_string();
        let arxiv = self.sources.call(sources::ARXIV, Call::Search, || {
            self.arxiv_query(&[
                ("search_query", words.join(" AND ").as_str()),
                ("max_results", n_str.as_str()),
            ])
        });
        if let (Err(a), Err(b)) = (&crossref, &arxiv) {
            return Err(format!("{a}; {b}"));
        }
        // 번갈아 넣는다(한쪽 색인만 채우지 않게). 철회된 것, 제목 없는 것, 같은 논문은 뺀다
        let (mut c, mut a) = (
            crossref.unwrap_or_default().into_iter(),
            arxiv.unwrap_or_default().into_iter(),
        );
        let mut out: Vec<Paper> = Vec::new();
        loop {
            let (x, y) = (c.next(), a.next());
            if x.is_none() && y.is_none() {
                break;
            }
            for p in [x, y].into_iter().flatten() {
                if p.retracted.is_none() && !p.title.is_empty() && !out.iter().any(|o| o.id == p.id)
                {
                    out.push(p);
                }
            }
        }
        out.truncate(n);
        Ok(out)
    }
}

/// arXiv 검색어: 낱말을 모두 AND로 묶으므로 불용어("in", "the")가 있으면 결과가 0건이 된다. 빼고 6개까지
fn arxiv_words(q: &str) -> Vec<String> {
    const STOP: [&str; 24] = [
        "the", "and", "for", "with", "from", "into", "that", "this", "are", "was", "were", "how",
        "why", "what", "when", "does", "can", "its", "their", "about", "using", "via", "than",
        "not",
    ];
    let mut out: Vec<String> = Vec::new();
    for w in q.split(|c: char| !c.is_alphanumeric()) {
        let w = w.to_lowercase();
        if w.chars().count() >= 3 && !STOP.contains(&w.as_str()) && !out.contains(&w) {
            out.push(w);
        }
    }
    out.truncate(6);
    out
}

fn first_str(v: &Value) -> Option<String> {
    v.as_array()?
        .first()?
        .as_str()
        .map(|s| {
            html_text(s)
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        })
        .filter(|s| !s.is_empty())
}

/// Crossref 기록 하나. DOI가 없으면 `None`
pub fn crossref_paper(m: &Value) -> Option<Paper> {
    let id = doi_id(m["DOI"].as_str()?)?;
    let year = [
        "published",
        "issued",
        "published-print",
        "published-online",
        "created",
    ]
    .iter()
    .find_map(|k| m[*k]["date-parts"][0][0].as_i64())
    .map(|y| y as i32);
    let authors = m["author"]
        .as_array()
        .map(|a| {
            a.iter()
                .take(3)
                .filter_map(|p| {
                    p["family"]
                        .as_str()
                        .or_else(|| p["name"].as_str())
                        .map(str::to_string)
                })
                .collect()
        })
        .unwrap_or_default();
    let abstract_text = m["abstract"]
        .as_str()
        .map(|a| {
            html_text(a)
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default();
    Some(Paper {
        id,
        title: first_str(&m["title"]).unwrap_or_default(),
        year,
        venue: first_str(&m["container-title"]),
        authors,
        abstract_text,
        retracted: crossref_retraction(m),
    })
}

/// 철회·취소 표시. 철회된 논문에는 `updated-by`에, 철회 공지 자체에는 `update-to`에 붙는다(둘 다 출처로 쓰지 않는다)
fn crossref_retraction(m: &Value) -> Option<String> {
    const BAD: [&str; 4] = ["retraction", "withdrawal", "removal", "partial_retraction"];
    for (field, what) in [("updated-by", "철회된 논문"), ("update-to", "철회 공지")] {
        for u in m[field].as_array().into_iter().flatten() {
            let t = u["type"].as_str().unwrap_or("").to_ascii_lowercase();
            if BAD.contains(&t.as_str()) {
                let source = u["source"].as_str().unwrap_or("publisher");
                return Some(format!("{what}: {t}, {source}"));
            }
        }
    }
    if m["type"].as_str() == Some("retraction") {
        return Some("철회 공지".into());
    }
    None
}

fn tag<'a>(entry: &'a str, name: &str) -> Option<&'a str> {
    let open = entry.find(&format!("<{name}"))?;
    let after = &entry[open..];
    let start = after.find('>')? + 1;
    let end = after.find(&format!("</{name}>"))?;
    (start <= end).then(|| &after[start..end])
}

fn xml_text(s: &str) -> String {
    html_text(s)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// arXiv 응답(Atom)의 논문들. 오류 항목은 뺀다
pub fn arxiv_papers(xml: &str) -> Vec<Paper> {
    let mut out = Vec::new();
    for chunk in xml.split("<entry>").skip(1) {
        let entry = chunk.split("</entry>").next().unwrap_or("");
        let Some(raw_id) = tag(entry, "id") else {
            continue;
        };
        let raw_id = xml_text(raw_id);
        if raw_id.contains("/api/errors") {
            continue;
        }
        let Some(id) = raw_id.split("/abs/").nth(1).and_then(arxiv_id) else {
            continue;
        };
        let comment = tag(entry, "arxiv:comment")
            .map(xml_text)
            .unwrap_or_default();
        let withdrawn = comment.to_ascii_lowercase().contains("withdrawn");
        let mut authors = Vec::new();
        for a in entry.split("<author>").skip(1).take(3) {
            if let Some(n) = tag(a, "name") {
                authors.push(xml_text(n));
            }
        }
        out.push(Paper {
            id,
            title: tag(entry, "title").map(xml_text).unwrap_or_default(),
            year: tag(entry, "published").and_then(|p| xml_text(p).get(..4)?.parse().ok()),
            venue: tag(entry, "arxiv:journal_ref")
                .map(xml_text)
                .or_else(|| Some("arXiv".into())),
            authors,
            abstract_text: tag(entry, "summary").map(xml_text).unwrap_or_default(),
            retracted: withdrawn.then(|| format!("저자 철회: {comment}")),
        });
    }
    out
}

/// 두뇌에게 돌려줄 검색 결과(JSON 글). 초록은 줄인다
pub fn results_for_brain(papers: &[Paper]) -> String {
    let list: Vec<Value> = papers
        .iter()
        .map(|p| {
            serde_json::json!({
                "url": p.url(),
                "title": p.title,
                "year": p.year,
                "venue": p.venue,
                "authors": p.authors,
                "abstract": p.abstract_text.chars().take(ABSTRACT_CHARS).collect::<String>(),
            })
        })
        .collect();
    serde_json::json!({ "papers": list }).to_string()
}

/// 출처 확인: 논문 주소는 색인으로(있는가, 철회, 구절), 나머지는 [`Verifier`]로
pub struct Checker {
    web: Verifier,
    scholar: Arc<dyn Scholar>,
    cache: Mutex<HashMap<PaperId, Option<Paper>>>,
}

impl Checker {
    /// 진짜 색인(Crossref, arXiv)과 웹 확인. `allow_local`은 시험 두뇌(`mock/`)용: 웹 확인이 이 컴퓨터 안쪽 주소도 연다
    pub fn standard(allow_local: bool) -> Result<Self, BrainError> {
        let web = if allow_local {
            Verifier::allowing_local()?
        } else {
            Verifier::new()?
        };
        Ok(Self::new(web, Arc::new(Indexes::new()?)))
    }

    pub fn new(web: Verifier, scholar: Arc<dyn Scholar>) -> Self {
        Self {
            web,
            scholar,
            cache: Mutex::new(HashMap::new()),
        }
    }

    fn lookup(&self, id: &PaperId) -> Result<Option<Paper>, String> {
        if let Some(p) = self.cache.lock().ok().and_then(|c| c.get(id).cloned()) {
            return Ok(p);
        }
        let p = self.scholar.lookup(id)?;
        if let Ok(mut c) = self.cache.lock() {
            c.insert(id.clone(), p.clone());
        }
        Ok(p)
    }
}

impl SourceCheck for Checker {
    fn check(&self, url: &str, quote: &str) -> Result<(), String> {
        self.confirm(url, quote).map(|_| ())
    }

    fn confirm(&self, url: &str, quote: &str) -> Result<Confirmed, String> {
        let Some(id) = paper_id(url) else {
            return self.web.confirm(url, quote);
        };
        let wanted = comparable(quote);
        if yeobaek_core::text::char_len(&wanted) < crate::verify::MIN_QUOTE_CHARS {
            return Err("인용 구절이 너무 짧습니다".into());
        }
        let paper = self
            .lookup(&id)
            .map_err(|e| format!("학술 색인에 묻지 못했습니다 ({e})"))?
            .ok_or_else(|| match id {
                PaperId::Doi(_) => "DOI가 색인에 없습니다".to_string(),
                PaperId::Arxiv(_) => "arXiv 번호가 없습니다".to_string(),
            })?;
        if let Some(why) = &paper.retracted {
            return Err(format!("철회된 논문입니다 ({why})"));
        }
        let known = comparable(&format!("{} {}", paper.title, paper.abstract_text));
        if !known.contains(&wanted) {
            self.web.check(url, quote).map_err(|e| {
                format!("인용 구절이 초록에 없고 원문 쪽에서도 확인하지 못했습니다 ({e})")
            })?;
        }
        Ok(Confirmed {
            // 두뇌가 댄 주소(`다른곳/doi/…`)가 아니라 색인이 아는 주소
            url: Some(paper.url()),
            title: Some(paper.label()),
            facts: format!(
                "{} {}",
                paper.title,
                paper.year.map(|y| y.to_string()).unwrap_or_default()
            ),
        })
    }

    fn known(&self, papers: &[Paper]) {
        if let Ok(mut c) = self.cache.lock() {
            for p in papers {
                c.entry(p.id.clone()).or_insert_with(|| Some(p.clone()));
            }
        }
    }
}

/// 숫자 낱말들(쉼표 천 단위는 붙인다): "1,234명, 23.5%" → ["1234", "23.5"]
/// 색인에 보낼 검색어: 낱말 12개, 120자까지. 이메일·주소처럼 보이는 낱말은 뺀다.
/// 두뇌가 본문 문장을 통째로 검색어에 넣어도 사용자의 글이 색인으로 그대로 가지 않게 한다
pub const MAX_QUERY_WORDS: usize = 12;
pub const MAX_QUERY_CHARS: usize = 120;

pub fn search_terms(query: &str) -> String {
    let mut out = String::new();
    for w in query
        .split_whitespace()
        .filter(|w| !w.contains('@') && !w.contains("://") && !w.starts_with("www."))
        .take(MAX_QUERY_WORDS)
    {
        if out.chars().count() + 1 + w.chars().count() > MAX_QUERY_CHARS {
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(w);
    }
    out
}

pub fn numbers(s: &str) -> Vec<String> {
    static RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"[-\x{2212}\x{2013}]?(?:\d{1,3}(?:,\d{3})+(?:\.\d+)?|\d+(?:\.\d+)?)")
            .expect("정규식")
    });
    let mut out: Vec<String> = Vec::new();
    for m in re.find_iter(s) {
        let raw = m.as_str();
        let signed = raw.starts_with(['-', '\u{2212}', '\u{2013}']);
        let digits = raw
            .trim_start_matches(['-', '\u{2212}', '\u{2013}'])
            .replace(',', "");
        // 앞이 글자·숫자면 부호가 아니라 이음표다(2019-2023, A-3)
        let joined = s[..m.start()]
            .chars()
            .last()
            .is_some_and(char::is_alphanumeric);
        let n = if signed && !joined {
            format!("-{digits}")
        } else {
            digits
        };
        if !out.contains(&n) {
            out.push(n);
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use serde_json::json;

    use super::*;
    use crate::verify::tests::serve;

    #[test]
    fn paper_ids_are_read_from_many_address_forms() {
        let doi = Some(PaperId::Doi("10.1162/tacl_a_00638".into()));
        for s in [
            "https://doi.org/10.1162/tacl_a_00638",
            "http://dx.doi.org/10.1162/TACL_a_00638",
            "https://doi.org/10.1162%2Ftacl_a_00638",
            "doi:10.1162/tacl_a_00638",
            "10.1162/tacl_a_00638.",
            "https://direct.mit.edu/doi/abs/10.1162/tacl_a_00638",
            "https://dl.acm.org/doi/full/10.1162/tacl_a_00638",
        ] {
            assert_eq!(paper_id(s), doi, "{s}");
        }
        let arxiv = Some(PaperId::Arxiv("2307.03172".into()));
        for s in [
            "https://arxiv.org/abs/2307.03172",
            "https://arxiv.org/abs/2307.03172v3",
            "https://arxiv.org/pdf/2307.03172v2.pdf",
            "https://arxiv.org/pdf/2307.03172",
            "arXiv:2307.03172",
            "https://doi.org/10.48550/arXiv.2307.03172",
        ] {
            assert_eq!(paper_id(s), arxiv, "{s}");
        }
        assert_eq!(
            paper_id("https://arxiv.org/abs/hep-th/9901001v1"),
            Some(PaperId::Arxiv("hep-th/9901001".into()))
        );
        for s in [
            "https://example.com/paper",
            "https://arxiv.org/list/cs.CL/recent",
            "https://doi.org/",
            "https://example.com/doi/not-a-doi",
            "ftp://doi.org/10.1/x",
        ] {
            assert_eq!(paper_id(s), None, "{s}");
        }
        assert_eq!(
            PaperId::Arxiv("2307.03172".into()).url(),
            "https://arxiv.org/abs/2307.03172",
            "같은 논문은 한 주소로"
        );
    }

    pub(crate) fn crossref_record(doi: &str, retracted: bool) -> Value {
        let mut m = json!({
            "DOI": doi,
            "title": ["Lost in the Middle: How Language Models Use Long Contexts"],
            "container-title": ["Transactions of the Association for Computational Linguistics"],
            "published": { "date-parts": [[2024, 2, 23]] },
            "author": [{ "family": "Liu" }, { "family": "Lin" }, { "family": "Hewitt" }, { "family": "Paranjape" }],
            "abstract": "<jats:title>Abstract</jats:title><jats:p>We find that performance can degrade significantly \
                         when changing the position of relevant information &amp; that it is often highest at 20 documents.</jats:p>",
            "type": "journal-article",
        });
        if retracted {
            m["updated-by"] = json!([{ "type": "retraction", "DOI": "10.1234/notice", "source": "retraction-watch" }]);
        }
        m
    }

    #[test]
    fn crossref_records_are_read_with_retractions() {
        let p = crossref_paper(&crossref_record("10.1162/TACL_A_00638", false)).unwrap();
        assert_eq!(p.id, PaperId::Doi("10.1162/tacl_a_00638".into()));
        assert_eq!(p.year, Some(2024));
        assert_eq!(p.authors, ["Liu", "Lin", "Hewitt"]);
        assert!(
            p.abstract_text.starts_with("Abstract We find"),
            "{}",
            p.abstract_text
        );
        assert!(
            p.abstract_text.contains("information & that"),
            "문자 참조를 푼다"
        );
        assert_eq!(
            p.label(),
            "Lost in the Middle: How Language Models Use Long Contexts (2024, Transactions of the Association for Computational Linguistics)"
        );
        assert!(p.retracted.is_none());

        let r = crossref_paper(&crossref_record("10.1234/bad", true)).unwrap();
        assert!(r.retracted.unwrap().contains("retraction-watch"));
        // 철회 공지 자체도 출처가 아니다
        let mut notice = crossref_record("10.1234/notice", false);
        notice["update-to"] =
            json!([{ "type": "retraction", "DOI": "10.1234/bad", "source": "publisher" }]);
        assert!(
            crossref_paper(&notice)
                .unwrap()
                .retracted
                .unwrap()
                .starts_with("철회 공지")
        );
        assert!(crossref_paper(&json!({ "title": ["DOI 없음"] })).is_none());
    }

    pub(crate) const ARXIV_FEED: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <entry>
    <id>http://arxiv.org/abs/2307.03172v3</id>
    <published>2023-07-06T17:54:11Z</published>
    <title>Lost in the Middle: How Language Models
      Use Long Contexts</title>
    <summary>  We find that performance is often highest when relevant information
      occurs at the beginning or end of the input context.</summary>
    <author><name>Nelson F. Liu</name></author>
    <author><name>Kevin Lin</name></author>
    <arxiv:journal_ref xmlns:arxiv="http://arxiv.org/schemas/atom">TACL 2024</arxiv:journal_ref>
  </entry>
  <entry>
    <id>http://arxiv.org/abs/1234.56789v2</id>
    <published>2012-01-01T00:00:00Z</published>
    <title>A Withdrawn Result</title>
    <summary>Nothing.</summary>
    <arxiv:comment xmlns:arxiv="http://arxiv.org/schemas/atom">This paper has been withdrawn by the author due to an error</arxiv:comment>
  </entry>
  <entry>
    <id>http://arxiv.org/api/errors#incorrect_id_format_for_x</id>
    <title>Error</title>
  </entry>
</feed>"#;

    #[test]
    fn arxiv_feed_is_read_and_withdrawn_papers_are_marked() {
        let ps = arxiv_papers(ARXIV_FEED);
        assert_eq!(ps.len(), 2, "오류 항목은 뺀다");
        assert_eq!(ps[0].id, PaperId::Arxiv("2307.03172".into()));
        assert_eq!(
            ps[0].title,
            "Lost in the Middle: How Language Models Use Long Contexts"
        );
        assert_eq!(ps[0].year, Some(2023));
        assert_eq!(ps[0].venue.as_deref(), Some("TACL 2024"));
        assert_eq!(ps[0].authors, ["Nelson F. Liu", "Kevin Lin"]);
        assert!(ps[0].abstract_text.starts_with("We find that performance"));
        assert!(ps[0].retracted.is_none());
        assert!(ps[1].retracted.as_deref().unwrap().starts_with("저자 철회"));
    }

    #[test]
    fn arxiv_words_drop_stopwords() {
        assert_eq!(
            arxiv_words("Lost in the Middle: how language models use long-contexts"),
            ["lost", "middle", "language", "models", "use", "long"]
        );
    }

    #[test]
    fn search_terms_are_short_and_drop_addresses() {
        assert_eq!(
            search_terms("lost in the middle  me@mail.example https://x.example/a"),
            "lost in the middle"
        );
        let long = "word ".repeat(40);
        assert_eq!(search_terms(&long).split(' ').count(), MAX_QUERY_WORDS);
        assert!(
            search_terms(&"가나다라마바사아자차 ".repeat(20))
                .chars()
                .count()
                <= MAX_QUERY_CHARS
        );
    }

    #[test]
    fn numbers_are_normalized() {
        assert_eq!(
            numbers("1,234명 중 23.5%가 2023년에"),
            ["1234", "23.5", "2023"]
        );
        assert_eq!(numbers("20 documents, 20%"), ["20"]);
        // 부호는 숫자의 일부다. 이음표는 아니다
        assert_eq!(numbers("−3.2% 감소, -5"), ["-3.2", "-5"]);
        assert_eq!(numbers("2019-2023년, 3–4개"), ["2019", "2023", "3", "4"]);
        assert_ne!(numbers("−3.2%"), numbers("3.2% 증가"));
        assert!(numbers("숫자 없음").is_empty());
    }

    /// 진짜 색인 클라이언트를 가짜 서버에 붙인다: 주소 꼴(DOI의 /는 %2F), 404는 없음, 검색은 두 색인을 번갈아, 철회는 뺌
    #[test]
    fn indexes_look_up_and_search_both_sources() {
        let hit = json!({ "message": crossref_record("10.1162/tacl_a_00638", false) }).to_string();
        let found = json!({ "message": { "items": [
            crossref_record("10.1234/bad", true),
            crossref_record("10.1162/tacl_a_00638", false),
        ] } })
        .to_string();
        let base = serve(vec![
            (
                "/works/10.1162%2Ftacl_a_00638",
                200,
                "application/json",
                hit,
            ),
            (
                "/works?query.bibliographic=lost+middle&rows=4",
                200,
                "application/json",
                found,
            ),
            (
                "/api/query?id_list=2307.03172",
                200,
                "application/atom+xml",
                ARXIV_FEED.into(),
            ),
            (
                "/api/query?search_query=all%3Alost+AND+all%3Amiddle&max_results=2",
                200,
                "application/atom+xml",
                ARXIV_FEED.into(),
            ),
        ]);
        let ix = Indexes::at(&base, &base).unwrap();
        let p = ix
            .lookup(&PaperId::Doi("10.1162/tacl_a_00638".into()))
            .unwrap()
            .unwrap();
        assert_eq!(p.year, Some(2024));
        assert_eq!(ix.lookup(&PaperId::Doi("10.9/none".into())).unwrap(), None);
        let a = ix
            .lookup(&PaperId::Arxiv("2307.03172".into()))
            .unwrap()
            .unwrap();
        assert_eq!(a.year, Some(2023));

        let got = ix.search("lost middle", 2).unwrap();
        let ids: Vec<String> = got.iter().map(|p| p.id.key()).collect();
        // 첫 차례: Crossref 첫째는 철회라 빠지고 arXiv 첫째, 둘째 차례: Crossref 둘째
        assert_eq!(ids, ["arxiv:2307.03172", "doi:10.1162/tacl_a_00638"]);
        assert!(got.iter().all(|p| p.retracted.is_none()));

        // 끈 자료원에는 가지 않고 켠 쪽만으로 찾는다. 끈 색인의 논문은 확인할 수 없다(없음이 아니라 오류)
        let set = |crossref: bool, arxiv: bool| {
            let c = |on| sources::SourceConfig { on, per_day: 5 };
            ix.sources.configure(
                [
                    (sources::CROSSREF.to_string(), c(crossref)),
                    (sources::ARXIV.to_string(), c(arxiv)),
                ]
                .into(),
            );
        };
        set(true, false);
        let only = ix.search("lost middle", 2).unwrap();
        assert!(!only.is_empty() && only.iter().all(|p| matches!(p.id, PaperId::Doi(_))));
        assert!(ix.lookup(&PaperId::Arxiv("2307.03172".into())).is_err());
        assert!(ix.ready());
        set(false, false);
        assert!(!ix.ready());
        assert!(ix.search("lost middle", 2).unwrap_err().contains("꺼 둔"));

        // 색인이 둘 다 닿지 않으면 오류
        let dead = Indexes::at("http://127.0.0.1:9", "http://127.0.0.1:9").unwrap();
        assert!(dead.search("x", 2).is_err());
        assert!(dead.lookup(&PaperId::Doi("10.1234/x".into())).is_err());
    }

    /// 차례대로 (상태, 본문)을 내주는 서버. 받은 요청 수를 센다
    fn serve_seq(replies: Vec<(u16, String)>) -> (String, Arc<Mutex<usize>>) {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let count = Arc::new(Mutex::new(0));
        let c = count.clone();
        std::thread::spawn(move || {
            for (status, body) in replies {
                let (stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream);
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).is_err() || line == "\r\n" || line.is_empty() {
                        break;
                    }
                }
                *c.lock().unwrap() += 1;
                let resp = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\nretry-after: 0\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = reader.get_mut().write_all(resp.as_bytes());
            }
        });
        (base, count)
    }

    /// 429면 한 번만 다시 묻는다. 또 429면 바쁘다고 알린다
    #[test]
    fn busy_index_is_asked_again_once() {
        let hit = json!({ "message": crossref_record("10.1162/tacl_a_00638", false) }).to_string();
        let (base, n) = serve_seq(vec![(429, "{}".into()), (200, hit)]);
        let ix = Indexes::at(&base, &base).unwrap();
        assert!(
            ix.lookup(&PaperId::Doi("10.1162/tacl_a_00638".into()))
                .unwrap()
                .is_some()
        );
        assert_eq!(*n.lock().unwrap(), 2);

        let (base, n) = serve_seq(vec![(429, "{}".into()), (429, "{}".into())]);
        let ix = Indexes::at(&base, &base).unwrap();
        let e = ix
            .lookup(&PaperId::Doi("10.1162/tacl_a_00638".into()))
            .unwrap_err();
        assert!(e.contains("429"), "{e}");
        assert_eq!(*n.lock().unwrap(), 2);
    }

    /// 가짜 색인: 정해 둔 논문만 안다
    pub(crate) struct Known(pub Vec<Paper>);

    impl Scholar for Known {
        fn lookup(&self, id: &PaperId) -> Result<Option<Paper>, String> {
            Ok(self.0.iter().find(|p| &p.id == id).cloned())
        }
        fn search(&self, _: &str, _: usize) -> Result<Vec<Paper>, String> {
            Ok(self.0.clone())
        }
    }

    pub(crate) fn known() -> Arc<Known> {
        let mut bad = crossref_paper(&crossref_record("10.1234/bad", true)).unwrap();
        bad.abstract_text = "this result was later retracted by the journal".into();
        Arc::new(Known(vec![
            crossref_paper(&crossref_record("10.1162/tacl_a_00638", false)).unwrap(),
            arxiv_papers(ARXIV_FEED).remove(0),
            bad,
        ]))
    }

    /// 논문 출처: 있는가, 철회되었나, 구절이 초록에 있나. 통과하면 제목을 색인의 것으로
    #[test]
    fn checker_verifies_papers_against_the_index() {
        let c = Checker::new(Verifier::allowing_local().unwrap(), known());
        let ok = c
            .confirm(
                "https://doi.org/10.1162/tacl_a_00638",
                "performance can degrade significantly when changing the position",
            )
            .unwrap();
        assert!(
            ok.title
                .unwrap()
                .starts_with("Lost in the Middle: How Language Models Use Long Contexts (2024")
        );
        assert!(ok.facts.contains("2024"));

        let e = c
            .confirm(
                "https://doi.org/10.1234/bad",
                "this result was later retracted",
            )
            .unwrap_err();
        assert!(e.starts_with("철회된 논문입니다"), "{e}");
        let e = c
            .confirm(
                "https://doi.org/10.5555/nothing",
                "some long enough quote here",
            )
            .unwrap_err();
        assert_eq!(e, "DOI가 색인에 없습니다");
        let e = c
            .confirm("https://arxiv.org/abs/9999.99999", "some long enough quote")
            .unwrap_err();
        assert_eq!(e, "arXiv 번호가 없습니다");
        assert_eq!(
            c.confirm("https://arxiv.org/abs/2307.03172", "짧음")
                .unwrap_err(),
            "인용 구절이 너무 짧습니다"
        );

        // 초록에 없으면 원문 쪽을 연다. 원문 쪽에 있으면 통과(가짜 서버의 /doi/10.1162/... 쪽)
        let page = "<p>In the full text we also report a striking U-shaped curve.</p>".to_string();
        let base = serve(vec![("/doi/10.1162/tacl_a_00638", 200, "text/html", page)]);
        let full = format!("{base}/doi/10.1162/tacl_a_00638");
        // 다른 곳의 /doi/ 주소로 댔어도 보여주는 주소는 색인이 아는 주소
        assert_eq!(
            c.confirm(&full, "we also report a striking U-shaped curve")
                .unwrap()
                .url
                .as_deref(),
            Some("https://doi.org/10.1162/tacl_a_00638")
        );
        let e = c
            .confirm(&full, "a sentence that appears nowhere at all")
            .unwrap_err();
        assert!(e.starts_with("인용 구절이 초록에 없고"), "{e}");

        // 논문이 아닌 주소는 링크와 구절로
        let base = serve(vec![(
            "/page",
            200,
            "text/html",
            "<title> 통계 &amp; 자료 </title><p>공식 통계 자료의 구절입니다.</p>".into(),
        )]);
        // 제목은 두뇌가 댄 것이 아니라 그 쪽의 제목
        assert_eq!(
            c.confirm(&format!("{base}/page"), "공식 통계 자료의 구절입니다")
                .unwrap(),
            Confirmed {
                title: Some("통계 & 자료".into()),
                facts: "통계 & 자료".into(),
                url: None,
            }
        );
    }
}
