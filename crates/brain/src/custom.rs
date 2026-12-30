//! 직접 등록한 자료원: RSS·Atom 피드와 JSON API.
//!
//! - 주소의 `{q}`에는 검색어가, `{key}`에는 키체인의 키가 들어간다. `{q}`가 없으면 받은 목록에서 검색어가 든 것만 고른다.
//! - 이 컴퓨터 안쪽이나 사내망 주소는 부르지 않는다. 이름을 풀어 본 결과와 넘겨주기 앞에서도 본다.
//! - 키는 설정 파일에 쓰지 않는다. 주소에 키를 그대로 적으면 받지 않는다. 키가 있으면 https만 부르고 넘겨주기를 따르지 않는다
//!   (헤더에 실은 키가 다른 곳으로 따라가지 않게). 답에 키가 되돌아오면 지운다.
//! - 받은 글은 자료일 뿐이다. 항목의 주소도 http(s) 바깥 주소만 남긴다.
//!
//! 한계: 이름을 풀어 본 뒤 실제로 붙을 때 답이 바뀌는 것(DNS 되묶기)까지는 막지 못한다.

use std::net::ToSocketAddrs;
use std::time::Duration;

use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use yeobaek_core::text::one_line;

use crate::fetch::Fetch;
use crate::keys::Secret;
use crate::reference::Entry;
use crate::verify::{allowed, html_text, is_local};

/// 등록할 수 있는 수
pub const MAX_CUSTOM: usize = 30;
const NAME_CHARS: usize = 40;
const GAP: Duration = Duration::from_secs(1);
/// 두뇌에게 주는 항목 수: 글, 한 줄짜리 값
const ARTICLES: usize = 4;
const ROWS: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Feed,
    Json,
}

/// JSON에서 무엇을 읽나. 길은 점으로 잇는다(`response.items`)
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Map {
    /// 항목 목록이 있는 곳. 답 자체가 목록이면 빈 글
    pub list: String,
    pub title: String,
    /// 항목의 주소. 없으면 빈 글
    pub link: String,
    pub text: Vec<String>,
}

/// 등록한 자료원 하나(`[custom.<id>]`). 키는 여기 없다
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Custom {
    pub name: String,
    pub kind: Kind,
    pub url: String,
    /// 키를 싣는 헤더 이름. 없으면 주소의 `{key}` 자리
    #[serde(default)]
    pub header: Option<String>,
    #[serde(default)]
    pub map: Map,
}

/// 키체인 계정 이름
pub fn key_account(id: &str) -> String {
    format!("source:{id}")
}

impl Custom {
    /// 검색어 없이 목록을 주는 곳이라 새 글을 계속 가져올 수 있나
    pub fn watchable(&self) -> bool {
        !self.url.contains("{q}")
    }

    pub fn needs_key(&self) -> bool {
        self.header.is_some() || self.url.contains("{key}")
    }

    /// 받아도 되는 등록인가. 다듬은 것을 돌려준다
    pub fn checked(&self) -> Result<Custom, String> {
        let name = one_line(&self.name);
        if name.is_empty() || name.chars().count() > NAME_CHARS {
            return Err(format!("이름을 {NAME_CHARS}자 안으로 적어 주세요"));
        }
        let header = self
            .header
            .as_deref()
            .map(str::trim)
            .filter(|h| !h.is_empty())
            .map(str::to_string);
        if let Some(h) = &header
            && (h.len() > 60 || !h.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        {
            return Err("헤더 이름은 영문, 숫자, -만 쓸 수 있습니다".into());
        }
        let c = Custom {
            name,
            header,
            url: self.url.trim().to_string(),
            ..self.clone()
        };
        // 자리를 채운 두 주소의 호스트가 같아야 한다(자리는 호스트 뒤에만)
        let (a, b) = (c.fill("a", "a")?, c.fill("b", "b")?);
        if a.origin() != b.origin() {
            return Err("{q}와 {key}는 주소의 호스트 뒤에만 쓸 수 있습니다".into());
        }
        if !a.username().is_empty() || a.password().is_some() {
            return Err("주소에 아이디나 비밀번호를 적을 수 없습니다".into());
        }
        if c.needs_key() && a.scheme() != "https" {
            return Err("키가 필요한 자료 찾는 곳은 https 주소만 씁니다".into());
        }
        let template = c.url.replace("{key}", "__KEY__");
        let template = Url::parse(&template).map_err(|_| "주소가 올바르지 않습니다")?;
        for (k, v) in template.query_pairs() {
            if secret_name(&k) && !v.is_empty() && v != "__KEY__" {
                return Err(format!(
                    "주소에 키가 그대로 있습니다. {k}= 뒤를 {{key}}로 바꾸고, 키는 키 칸에 넣어 주세요"
                ));
            }
        }
        if c.kind == Kind::Json && c.map.text.len() > 12 {
            return Err("인용할 칸은 12개까지 고를 수 있습니다".into());
        }
        Ok(c)
    }

    /// 주소의 호스트
    pub fn host(&self) -> Option<String> {
        Some(self.fill("", "").ok()?.host_str()?.to_ascii_lowercase())
    }

    fn fill(&self, query: &str, key: &str) -> Result<Url, String> {
        let raw = self
            .url
            .replace("{q}", &encode(query))
            .replace("{key}", &encode_key(key));
        Url::parse(&raw).map_err(|_| "주소가 올바르지 않습니다".into())
    }
}

/// 비밀을 담는 칸 이름인가: `apiKey`, `serviceKey`, `access_token` 등. `keyword`는 아니다
fn secret_name(name: &str) -> bool {
    let n: String = name
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect();
    ["key", "token", "secret", "password", "passwd"]
        .iter()
        .any(|end| n.ends_with(end))
}

fn encode(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes())
        .collect::<String>()
        .replace('+', "%20")
}

/// 공공데이터 키는 이미 `%2B`처럼 바뀐 꼴로도 준다. 그런 키는 다시 바꾸지 않는다
fn encode_key(key: &str) -> String {
    let b = key.as_bytes();
    let done = key.contains('%')
        && b.iter().enumerate().all(|(i, c)| match c {
            b'%' => b
                .get(i + 1..i + 3)
                .is_some_and(|h| h.iter().all(u8::is_ascii_hexdigit)),
            c => c.is_ascii_alphanumeric() || b"-_.~".contains(c),
        });
    if done { key.to_string() } else { encode(key) }
}

/// 바깥 주소인가. 이름을 풀 수 없으면 넘어간다(프록시 뒤에서는 프록시가 푼다. 못 붙으면 연결 실패로 끝난다)
fn outside(url: &Url, allow_local: bool) -> Result<(), String> {
    allowed(url, allow_local)?;
    if allow_local {
        return Ok(());
    }
    let (Some(host), Some(port)) = (url.host_str(), url.port_or_known_default()) else {
        return Err("주소가 올바르지 않습니다".into());
    };
    if let Ok(mut found) = (host, port).to_socket_addrs()
        && found.any(|a| is_local(a.ip()))
    {
        return Err("사용자 컴퓨터 안쪽 주소는 열지 않습니다".into());
    }
    Ok(())
}

/// 자료원을 부른다. 받은 바이트를 그대로 돌려준다
fn fetch(
    c: &Custom,
    key: Option<&Secret>,
    query: &str,
    allow_local: bool,
) -> Result<Vec<u8>, String> {
    if c.needs_key() && key.is_none() {
        return Err("키가 없습니다. 지우고 키와 함께 다시 등록해 주세요".into());
    }
    let key = key.map_or("", Secret::expose);
    let url = c.fill(query, key)?;
    outside(&url, allow_local)?;
    let keyed = c.needs_key();
    let policy = reqwest::redirect::Policy::custom(move |a| {
        if keyed || a.previous().len() >= 5 || outside(a.url(), allow_local).is_err() {
            a.error("넘겨주기 거절")
        } else {
            a.follow()
        }
    });
    let f = Fetch::with_redirects(&url.origin().ascii_serialization(), GAP, policy)
        .map_err(|e| e.to_string())?;
    let header = match &c.header {
        Some(h) if h.eq_ignore_ascii_case("authorization") => {
            Some((h.as_str(), format!("Bearer {key}")))
        }
        Some(h) => Some((h.as_str(), key.to_string())),
        None => None,
    };
    let body = f.get_bytes(url, header)?.ok_or("HTTP 404")?;
    if key.is_empty() {
        return Ok(body);
    }
    // 그대로, 주소에 넣은 꼴, JSON에서 `/`를 피한 꼴
    Ok([key.to_string(), encode_key(key), key.replace('/', "\\/")]
        .iter()
        .fold(body, |b, k| strip(b, k.as_bytes())))
}

/// 넣은 글이 키 꼴인가(자료원마다 꼴이 달라 띄어쓰기와 길이만 본다). 문구에 키는 없다
pub fn check_key(raw: &str) -> Result<Secret, String> {
    let k = raw.trim();
    if k.len() < 4 {
        return Err("키가 너무 짧습니다. 끝까지 복사했는지 봐 주세요".into());
    }
    if !k.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("키에 띄어쓰기나 영문, 숫자, 기호가 아닌 글자가 있습니다".into());
    }
    Ok(Secret::new(k))
}

/// 답에 되돌아온 키를 지운다
fn strip(body: Vec<u8>, key: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len());
    let mut i = 0;
    while i < body.len() {
        if body[i..].starts_with(key) {
            out.extend_from_slice("…".as_bytes());
            i += key.len();
        } else {
            out.push(body[i]);
            i += 1;
        }
    }
    out
}

/// 등록한 자료원에서 찾는다
pub(crate) fn search(
    id: &str,
    c: &Custom,
    key: Option<&Secret>,
    query: &str,
    allow_local: bool,
) -> Result<Vec<Entry>, String> {
    let all = list(id, c, key, query, allow_local)?;
    Ok(pick(all, if c.url.contains("{q}") { "" } else { query }))
}

/// 받은 항목 전부
pub(crate) fn list(
    id: &str,
    c: &Custom,
    key: Option<&Secret>,
    query: &str,
    allow_local: bool,
) -> Result<Vec<Entry>, String> {
    let body = fetch(c, key, query, allow_local)?;
    let base = c.fill("", "")?;
    match c.kind {
        Kind::Feed => Ok(feed_entries(id, c, &base, &body)?.1),
        Kind::Json => json_entries(id, c, &base, &parse_json(&body)?, allow_local),
    }
}

/// 검색어의 낱말이 많이 든 순서로. 하나도 없는 것은 뺀다. 검색어가 비면 온 순서 그대로
fn pick(all: Vec<Entry>, query: &str) -> Vec<Entry> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let mut scored: Vec<(usize, Entry)> = all
        .into_iter()
        .map(|e| {
            let hay = format!("{} {}", e.title, e.text).to_lowercase();
            (words.iter().filter(|w| hay.contains(*w)).count(), e)
        })
        .filter(|(n, _)| words.is_empty() || *n > 0)
        .collect();
    scored.sort_by_key(|(n, _)| std::cmp::Reverse(*n));
    let rows = scored.first().is_some_and(|(_, e)| e.whole_line);
    scored
        .into_iter()
        .take(if rows { ROWS } else { ARTICLES })
        .map(|(_, e)| e)
        .collect()
}

/// 항목의 주소: 피드 주소에 맞춰 펴고, 바깥 http(s) 주소만. 없거나 이상하면 자료원의 첫 쪽
fn item_url(base: &Url, raw: Option<&str>, allow_local: bool) -> String {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|s| base.join(s).ok())
        .filter(|u| allowed(u, allow_local).is_ok())
        .map(String::from)
        .unwrap_or_else(|| format!("{}/", base.origin().ascii_serialization()))
}

/// 피드의 (제목, 항목들)
fn feed_entries(
    id: &str,
    c: &Custom,
    base: &Url,
    body: &[u8],
) -> Result<(String, Vec<Entry>), String> {
    let feed = feed_rs::parser::parse(body).map_err(|_| "피드로 읽지 못했습니다")?;
    let clean = |s: &str| one_line(&html_text(s));
    let title = feed.title.map(|t| clean(&t.content)).unwrap_or_default();
    let entries = feed
        .entries
        .into_iter()
        .filter_map(|e| {
            let title = clean(&e.title?.content);
            let body = e
                .summary
                .map(|t| t.content)
                .or(e.content.and_then(|c| c.body))
                .map(|t| clean(&t))
                .unwrap_or_default();
            if title.is_empty() {
                return None;
            }
            Some(Entry {
                source: id.to_string(),
                // 링크가 여럿이면 글 자체를 가리키는 것(rel 없음, alternate)
                url: item_url(
                    base,
                    e.links
                        .iter()
                        .find(|l| l.rel.as_deref().is_none_or(|r| r == "alternate"))
                        .map(|l| l.href.as_str()),
                    false,
                ),
                title: format!("{title} ({})", c.name),
                text: format!("{title}\n{body}").trim().to_string(),
                whole_line: false,
            })
        })
        .collect();
    Ok((title, entries))
}

fn parse_json(body: &[u8]) -> Result<Value, String> {
    let body = body.strip_prefix(b"\xef\xbb\xbf").unwrap_or(body);
    serde_json::from_slice(body).map_err(|_| "JSON으로 읽지 못했습니다".into())
}

fn at<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.')
        .filter(|p| !p.is_empty())
        .try_fold(v, |v, p| match v {
            Value::Array(a) => a.get(p.parse::<usize>().ok()?),
            _ => v.get(p),
        })
}

fn scalar(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(one_line(&html_text(s))),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
    .filter(|s| !s.is_empty())
}

fn json_entries(
    id: &str,
    c: &Custom,
    base: &Url,
    v: &Value,
    allow_local: bool,
) -> Result<Vec<Entry>, String> {
    let list = at(v, &c.map.list)
        .and_then(Value::as_array)
        .ok_or("정해 둔 자리에 목록이 없습니다")?;
    Ok(list
        .iter()
        .filter_map(|item| {
            let title = scalar(at(item, &c.map.title)?)?;
            let values: Vec<String> = c
                .map
                .text
                .iter()
                .filter_map(|p| scalar(at(item, p)?))
                .collect();
            // 글 하나면 그 안의 구절을, 값 여럿이나 숫자면 한 줄 전체를 옮겨야 통과한다
            let prose = values.len() == 1 && values[0].parse::<f64>().is_err();
            let text = if prose {
                format!("{title}\n{}", values[0])
            } else {
                std::iter::once(title.clone())
                    .chain(values)
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let link = (!c.map.link.is_empty())
                .then(|| at(item, &c.map.link).and_then(Value::as_str))
                .flatten();
            Some(Entry {
                source: id.to_string(),
                url: item_url(base, link, allow_local),
                title: format!("{title} ({})", c.name),
                text,
                whole_line: !prose,
            })
        })
        .collect())
}

/// 등록하기 전에 불러와 본 것
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Inspection {
    /// 실제로 쓸 주소, 종류, 읽을 자리(짐작)까지 채운 등록
    pub draft: Custom,
    /// JSON 안에서 찾은 목록들. 큰 것부터
    pub lists: Vec<Listing>,
    pub samples: Vec<Sample>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Listing {
    pub path: String,
    pub count: usize,
    pub fields: Vec<Field>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Field {
    pub path: String,
    pub sample: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Sample {
    pub title: String,
    pub url: String,
    pub text: String,
}

/// 불러와 보고 무엇인지 알아낸다. 블로그 첫 쪽 같은 HTML이면 그 쪽이 알리는 피드를 따라간다
pub fn inspect(draft: &Custom, key: Option<&Secret>, query: &str) -> Result<Inspection, String> {
    inspect_at(draft, key, query, false)
}

fn inspect_at(
    draft: &Custom,
    key: Option<&Secret>,
    query: &str,
    allow_local: bool,
) -> Result<Inspection, String> {
    let named = !draft.name.trim().is_empty();
    let mut c = Custom {
        name: if named {
            draft.name.clone()
        } else {
            "새 자료 찾는 곳".into()
        },
        ..draft.clone()
    }
    .checked()?;
    let query = crate::scholar::search_terms(query);
    if c.url.contains("{q}") && query.is_empty() {
        return Err("시험해 볼 검색어를 적어 주세요".into());
    }
    let mut body = fetch(&c, key, &query, allow_local)?;
    let mut base = c.fill("", "")?;
    if !c.needs_key()
        && !c.url.contains("{q}")
        && let Some(href) = feed_link(&body)
    {
        c.url = base
            .join(&href)
            .map_err(|_| "쪽이 알리는 피드 주소가 이상합니다")?
            .into();
        c = c.checked()?;
        body = fetch(&c, None, "", allow_local)?;
        base = c.fill("", "")?;
    }
    let tail = format!(" ({})", c.name);
    let (lists, entries) = match parse_json(&body) {
        Ok(v) => {
            c.kind = Kind::Json;
            let lists = listings(&v);
            if at(&v, &c.map.list).is_none_or(|l| !l.is_array()) || c.map.title.is_empty() {
                let first = lists.first().ok_or(
                    "JSON은 받았지만 항목 목록을 찾지 못했습니다. 주소나 키가 맞는지 봐 주세요",
                )?;
                c.map = guess(first);
            }
            let entries = json_entries("", &c, &base, &v, allow_local)?;
            (lists, entries)
        }
        Err(_) => {
            c.kind = Kind::Feed;
            c.map = Map::default();
            let (title, entries) = feed_entries("", &c, &base, &body)
                .map_err(|_| "RSS나 JSON으로 읽지 못했습니다. 피드나 API의 주소인지 봐 주세요")?;
            if !named && !title.is_empty() {
                c.name = title.chars().take(NAME_CHARS).collect();
            }
            (Vec::new(), entries)
        }
    };
    if !named && c.kind == Kind::Json {
        c.name = base
            .host_str()
            .unwrap_or("")
            .chars()
            .take(NAME_CHARS)
            .collect();
    }
    // 카드에 붙는 "(자료원 이름)"은 여기서는 군더더기다
    let bare = |s: &str| s.strip_suffix(&tail).unwrap_or(s).to_string();
    let short = |s: &str, n: usize| s.chars().take(n).collect::<String>();
    Ok(Inspection {
        samples: entries
            .into_iter()
            .take(3)
            .map(|e| Sample {
                title: short(&bare(&e.title), 120),
                url: e.url,
                text: short(&e.text, 240),
            })
            .collect(),
        lists,
        draft: c,
    })
}

/// HTML의 `<link rel="alternate" type="application/rss+xml" href="…">`
fn feed_link(body: &[u8]) -> Option<String> {
    let html = String::from_utf8_lossy(&body[..body.len().min(200_000)]);
    let head = html.trim_start().to_lowercase();
    if !(head.starts_with("<!doctype html") || head.starts_with("<html")) {
        return None;
    }
    static TAG: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    static HREF: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let tag = TAG.get_or_init(|| regex::Regex::new(r"(?is)<link\b[^>]*>").expect("정규식"));
    let href = HREF.get_or_init(|| {
        regex::Regex::new(r#"(?is)\bhref\s*=\s*(?:"([^"]*)"|'([^']*)')"#).expect("정규식")
    });
    tag.find_iter(&html).map(|m| m.as_str()).find_map(|t| {
        let l = t.to_lowercase();
        if !(l.contains("alternate")
            && (l.contains("application/rss+xml") || l.contains("application/atom+xml")))
        {
            return None;
        }
        let c = href.captures(t)?;
        let raw = c.get(1).or(c.get(2))?.as_str();
        Some(raw.replace("&amp;", "&"))
    })
}

fn listings(v: &Value) -> Vec<Listing> {
    fn walk(v: &Value, path: &str, depth: usize, out: &mut Vec<Listing>) {
        match v {
            Value::Array(a) if a.first().is_some_and(Value::is_object) => {
                let mut fields = Vec::new();
                leaves(&a[0], "", 0, &mut fields);
                out.push(Listing {
                    path: path.to_string(),
                    count: a.len(),
                    fields,
                });
            }
            Value::Array(a) if depth < 4 => {
                for (i, x) in a.iter().enumerate().take(4) {
                    walk(x, &join(path, &i.to_string()), depth + 1, out);
                }
            }
            Value::Object(o) if depth < 4 => {
                // 점이 든 이름은 길로 적을 수 없다
                for (k, x) in o.iter().filter(|(k, _)| !k.contains('.')).take(50) {
                    walk(x, &join(path, k), depth + 1, out);
                }
            }
            _ => {}
        }
    }
    fn leaves(v: &Value, path: &str, depth: usize, out: &mut Vec<Field>) {
        let Value::Object(o) = v else { return };
        for (k, x) in o.iter().filter(|(k, _)| !k.contains('.')) {
            if out.len() >= 40 {
                return;
            }
            let p = join(path, k);
            if let Some(s) = scalar(x) {
                out.push(Field {
                    path: p,
                    sample: s.chars().take(60).collect(),
                });
            } else if depth < 2 {
                leaves(x, &p, depth + 1, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(v, "", 0, &mut out);
    out.retain(|l| !l.fields.is_empty());
    out.sort_by_key(|l| std::cmp::Reverse(l.count));
    out.truncate(8);
    out
}

fn join(a: &str, b: &str) -> String {
    if a.is_empty() {
        b.to_string()
    } else {
        format!("{a}.{b}")
    }
}

/// 이름을 보고 읽을 자리를 짐작한다. 사용자가 화면에서 고칠 수 있다
fn guess(l: &Listing) -> Map {
    let find = |names: &[&str]| {
        names.iter().find_map(|n| {
            l.fields
                .iter()
                .find(|f| {
                    f.path
                        .rsplit('.')
                        .next()
                        .unwrap_or("")
                        .eq_ignore_ascii_case(n)
                })
                .map(|f| f.path.clone())
        })
    };
    let link = find(&["link", "html_url", "url", "href", "homepage"])
        .filter(|p| {
            l.fields
                .iter()
                .any(|f| &f.path == p && f.sample.starts_with("http"))
        })
        .unwrap_or_default();
    let title = find(&[
        "title",
        "full_name",
        "name",
        "subject",
        "headline",
        "제목",
        "itm_nm",
    ])
    .or_else(|| {
        l.fields
            .iter()
            .find(|f| f.sample.parse::<f64>().is_err() && !f.sample.starts_with("http"))
            .map(|f| f.path.clone())
    })
    .unwrap_or_else(|| l.fields[0].path.clone());
    let text = find(&[
        "description",
        "summary",
        "abstract",
        "content",
        "body",
        "text",
        "내용",
    ])
    .filter(|t| *t != title)
    .into_iter()
    .collect();
    Map {
        list: l.path.clone(),
        title,
        link,
        text,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::verify::tests::serve;
    use serde_json::json;

    pub(crate) fn custom(url: &str) -> Custom {
        Custom {
            name: "내 자료".into(),
            kind: Kind::Feed,
            url: url.into(),
            header: None,
            map: Map::default(),
        }
    }

    const RSS: &str = r#"<?xml version="1.0"?><rss version="2.0"><channel><title>나무 소식</title>
<item><title>가로수 &lt;b&gt;그늘&lt;/b&gt;</title><link>/posts/1</link><description>&lt;p&gt;그늘은 &lt;b&gt;보도&lt;/b&gt;를 식힌다.&lt;/p&gt;</description></item>
<item><title>축제 안내</title><link>javascript:alert(1)</link><description>5월에 열린다.</description></item>
</channel></rss>"#;

    #[test]
    fn registrations_with_secrets_or_odd_addresses_are_refused() {
        let ok = |u: &str| custom(u).checked();
        assert!(ok(" https://a.kr/rss ").is_ok());
        assert!(ok("https://a.kr/s?keyword=나무&q={q}").is_ok());
        assert!(ok("https://a.kr/s?serviceKey={key}&q={q}").is_ok());
        for bad in [
            "https://a.kr/s?serviceKey=SECRET123",
            "https://a.kr/s?api_key=SECRET123",
            "https://a.kr/s?access-token=SECRET123",
            "https://me:SECRET123@a.kr/rss",
            "http://a.kr/s?k={key}",
            "https://{q}.kr/",
            "https://a.kr{q}/",
            "없는 주소",
        ] {
            let e = ok(bad).unwrap_err();
            assert!(!e.contains("SECRET123"), "{e}");
        }
        let mut c = custom("https://a.kr/");
        c.header = Some("X-Api-Key: a\r\nb".into());
        assert!(c.checked().is_err());
        c.header = Some(" X-Api-Key ".into());
        assert!(c.checked().unwrap().needs_key());
        c.name = " ".into();
        assert!(c.checked().is_err());
    }

    #[test]
    fn local_addresses_are_not_called() {
        for u in [
            "http://localhost:1/rss",
            "http://192.168.0.1/rss",
            "http://127.0.0.1/",
            "file:///etc/passwd",
        ] {
            assert!(inspect(&custom(u), None, "").is_err(), "{u}");
        }
        // 이름은 멀쩡해 보여도 안쪽으로 풀리면 막는다
        let u = Url::parse("http://localhost./").unwrap();
        assert!(outside(&u, false).is_err());
    }

    #[test]
    fn values_are_put_into_their_places() {
        let c = custom("https://a.kr/s?k={key}&q={q}");
        let at = |q, k| c.fill(q, k).unwrap().to_string();
        assert_eq!(
            at("나무 a&b", "x+/="),
            "https://a.kr/s?k=x%2B%2F%3D&q=%EB%82%98%EB%AC%B4%20a%26b"
        );
        assert!(
            at("q", "ab%2Bc%3D").contains("k=ab%2Bc%3D&"),
            "두 번 바꾸지 않는다"
        );
        assert_eq!(strip(b"a KEY b KEY".to_vec(), b"KEY"), "a … b …".as_bytes());
        assert!(check_key(" abcd1234\n").is_ok());
        for bad in ["", "abc", "ab cd ef", "키키키키"] {
            assert!(check_key(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn feeds_are_read_and_filtered_by_words() {
        let page = r#"<!DOCTYPE html><head><link rel="alternate" type="application/rss+xml" href="/rss"></head>"#;
        let base = serve(vec![
            ("/", 200, "text/html", page.into()),
            ("/rss", 200, "application/rss+xml", RSS.into()),
        ]);
        // 첫 쪽 주소를 넣어도 피드를 찾아간다. 이름은 피드 제목으로
        let mut d = custom(&format!("{base}/"));
        d.name = String::new();
        let got = inspect_at(&d, None, "", true).unwrap();
        assert_eq!(
            (got.draft.name.as_str(), got.draft.kind),
            ("나무 소식", Kind::Feed)
        );
        assert_eq!(got.draft.url, format!("{base}/rss"));
        assert_eq!(got.samples.len(), 2);
        assert_eq!(got.samples[0].title, "가로수 그늘");

        let c = custom("https://blog.example/rss");
        let u = Url::parse(&c.url).unwrap();
        let all = feed_entries("my-1", &c, &u, RSS.as_bytes()).unwrap().1;
        assert_eq!(all[0].title, "가로수 그늘 (내 자료)");
        assert_eq!(all[0].url, "https://blog.example/posts/1");
        assert_eq!(all[1].url, "https://blog.example/", "이상한 주소는 버린다");
        all[0].quoted("그늘은 보도를 식힌다").unwrap();
        assert_eq!(pick(all.clone(), "그늘 보도").len(), 1);
        assert_eq!(pick(all.clone(), "없는말").len(), 0);
        assert_eq!(pick(all, "").len(), 2);
    }

    #[test]
    fn json_places_are_found_and_numbers_need_the_whole_line() {
        let v = json!({ "meta": { "n": 2 }, "response": { "items": [
            { "C1_NM": "서울", "ITM_NM": "인구", "PRD_DE": "2024", "DT": 9331828, "u": { "x": "명" } },
            { "C1_NM": "부산", "ITM_NM": "인구", "PRD_DE": "2024", "DT": 3266598, "u": { "x": "명" } },
        ] } });
        let base = serve(vec![
            ("/api?q=pop", 200, "application/json", v.to_string()),
            (
                "/empty",
                200,
                "application/json",
                r#"{"error":"bad key"}"#.into(),
            ),
        ]);
        let got = inspect_at(&custom(&format!("{base}/api?q={{q}}")), None, "pop", true).unwrap();
        assert_eq!(got.draft.kind, Kind::Json);
        assert_eq!(got.lists[0].path, "response.items");
        assert_eq!(got.draft.map.title, "ITM_NM");
        assert!(got.lists[0].fields.iter().any(|f| f.path == "u.x"));

        let mut c = got.draft.clone();
        c.map = Map {
            list: "response.items".into(),
            title: "C1_NM".into(),
            link: String::new(),
            text: vec!["ITM_NM".into(), "PRD_DE".into(), "DT".into()],
        };
        let e = search("my-1", &c, None, "pop", true).unwrap();
        assert_eq!(e[0].text, "서울, 인구, 2024, 9331828");
        e[0].quoted("서울, 인구, 2024, 9331828").unwrap();
        assert!(e[0].quoted("인구, 2024, 9331828").is_err());

        let e = inspect_at(&custom(&format!("{base}/empty")), None, "", true).unwrap_err();
        assert!(e.contains("목록을 찾지"), "{e}");
    }

    /// 진짜 피드와 API: `cargo test -p yeobaek-brain real_custom -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_custom() {
        for (url, q, kind) in [
            ("https://pypi.org/rss/updates.xml", "", Kind::Feed),
            // 첫 쪽이 알리는 피드를 따라간다
            ("https://nodejs.org/en", "", Kind::Feed),
            (
                "https://registry.npmjs.org/-/v1/search?text={q}&size=5",
                "tauri",
                Kind::Json,
            ),
        ] {
            let mut d = custom(url);
            d.name = String::new();
            let got = inspect(&d, None, q).unwrap();
            println!("{:?}\n{:#?}", got.draft, got.samples);
            assert_eq!(got.draft.kind, kind);
            assert!(
                !search("my-1", &got.draft, None, q, false)
                    .unwrap()
                    .is_empty()
            );
        }
    }
}
