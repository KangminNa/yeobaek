//! 출처 확인(1묶음의 최소 검증 두 가지): 링크가 열리는가, 인용 구절이 원문에 있는가.
//!
//! - 주소는 http/https만 받는다. 사용자 컴퓨터 안쪽(localhost, 사설 IP)은 열지 않는다.
//!   두뇌가 낸 주소로 사용자 컴퓨터의 다른 서비스를 두드리지 않게 하려는 것이다. 넘겨주기(redirect)도 매번 같은 검사를 한다.
//! - 원문은 HTML이나 일반 글만 읽는다. PDF 등은 인용 구절을 확인할 수 없으니 통과시키지 않는다.
//! - 비교는 글자와 숫자만 남겨서 한다. 띄어쓰기, 문장 부호, 태그, HTML 문자 참조가 달라도 같은 구절로 본다.
//!
//! - 받은 쪽은 [`Verifier`]가 사는 동안(두뇌를 한 번 부르는 동안) 기억한다. 같은 쪽의 다른 구절은 다시 받지 않고 본다.
//! - 429(너무 잦음)면 말한 만큼 기다렸다 한 번만 다시 받는다. 오래 기다리라면 받지 않고, 그때까지 그 서버에 묻지 않는다.
//!
//! 한계: 이름 풀이(DNS) 결과가 사설 IP인 경우는 막지 못한다. 문자 집합이 UTF-8이 아닌 쪽은 구절을 못 찾아 버려진다.

use std::collections::HashMap;
use std::io::Read;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use reqwest::Url;
use reqwest::blocking::{Client, Response};
use reqwest::redirect::Policy;
use yeobaek_core::text::{char_len, one_line};

use crate::fetch::{MAX_RETRY_WAIT, retry_after};
use crate::{BrainError, SourceCheck};

const MAX_BYTES: u64 = 4 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(15);
const MAX_REDIRECTS: usize = 5;
/// 비교 꼴(글자·숫자만)로 이보다 짧은 구절은 아무 데서나 맞으므로 받지 않는다
pub(crate) const MIN_QUOTE_CHARS: usize = 8;
pub(crate) const MAX_QUOTE_CHARS: usize = 400;

/// 쪽이 열리지 않은 까닭의 머리말
pub(crate) const NOT_OPEN: &str = "링크가 열리지 않습니다";
pub(crate) const CUT_OFF: &str = "원문을 끝까지 받지 못했습니다";
pub(crate) const UNREADABLE: &str = "원문을 읽을 수 없는 형식입니다";

pub struct Verifier {
    client: Client,
    allow_local: bool,
    /// 주소(`#` 뒤 없이) → 받은 쪽, 또는 받지 못한 까닭(열리지 않는 쪽을 구절마다 기다리지 않게)
    pages: Mutex<HashMap<String, Result<Arc<Page>, String>>>,
}

/// 받은 쪽 하나
struct Page {
    title: Option<String>,
    /// 비교 꼴([`comparable`])
    text: String,
}

/// 429로 쉬라고 한 서버 → 다시 물어도 되는 때. 앱 안에서 함께 본다(자료 찾기도 지킨다)
fn holds() -> std::sync::MutexGuard<'static, HashMap<String, Instant>> {
    static HOLDS: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    HOLDS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

fn server(url: &Url) -> String {
    let port = url.port_or_known_default().unwrap_or(0);
    format!("{}:{port}", url.host_str().unwrap_or(""))
}

/// 기억할 때의 열쇠. `#` 뒤는 같은 쪽의 자리일 뿐이다
fn page_key(url: &Url) -> String {
    let mut u = url.clone();
    u.set_fragment(None);
    u.into()
}

impl Verifier {
    pub fn new() -> Result<Self, BrainError> {
        Self::build(false)
    }

    /// 사용자 컴퓨터 안쪽 주소도 연다. 시험용
    pub fn allowing_local() -> Result<Self, BrainError> {
        Self::build(true)
    }

    fn build(allow_local: bool) -> Result<Self, BrainError> {
        let policy = Policy::custom(move |attempt| {
            if attempt.previous().len() >= MAX_REDIRECTS {
                attempt.error("넘겨주기가 너무 많습니다")
            } else if let Err(why) = allowed(attempt.url(), allow_local) {
                attempt.error(why)
            } else {
                attempt.follow()
            }
        });
        let client = Client::builder()
            .timeout(TIMEOUT)
            .redirect(policy)
            .user_agent(concat!("yeobaek-verify/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| BrainError::Unavailable(e.to_string()))?;
        Ok(Self {
            client,
            allow_local,
            pages: Mutex::default(),
        })
    }

    /// 이 쪽을 이미 받았거나 받아 보았다. 다시 물어도 밖으로 나가지 않는다
    pub(crate) fn remembers(&self, url: &str) -> bool {
        let Ok(url) = Url::parse(url) else {
            return false;
        };
        self.pages
            .lock()
            .is_ok_and(|p| p.contains_key(&page_key(&url)))
    }

    fn page(&self, url: Url) -> Result<Arc<Page>, String> {
        let key = page_key(&url);
        if let Some(p) = self.pages.lock().ok().and_then(|p| p.get(&key).cloned()) {
            return p;
        }
        let page = self.fetch(url).map(Arc::new);
        if let Ok(mut p) = self.pages.lock() {
            p.insert(key, page.clone());
        }
        page
    }

    /// 쪽을 연다. 429면 한 번만 기다렸다 다시 연다
    fn open(&self, url: Url) -> Result<Response, String> {
        const BUSY: &str = "HTTP 429";
        let mut retried = false;
        loop {
            // 쉬라고 한 서버에는 묻지 않는다. 끝난 것은 지운다
            let now = Instant::now();
            let held = {
                let mut holds = holds();
                holds.retain(|_, until| *until > now);
                holds.contains_key(&server(&url))
            };
            if held {
                return Err(format!("{NOT_OPEN} ({BUSY})"));
            }
            let resp = self
                .client
                .get(url.clone())
                .send()
                .map_err(|e| format!("{NOT_OPEN} ({})", short(&e)))?;
            let status = resp.status();
            if status.is_success() {
                return Ok(resp);
            }
            if status.as_u16() != 429 {
                return Err(format!("{NOT_OPEN} (HTTP {})", status.as_u16()));
            }
            let wait = retry_after(&resp);
            if retried || wait > MAX_RETRY_WAIT {
                // 넘겨준 곳이 막았으면 그곳을 쉰다
                holds().insert(server(resp.url()), Instant::now() + wait);
                return Err(format!("{NOT_OPEN} ({BUSY})"));
            }
            retried = true;
            std::thread::sleep(wait);
        }
    }

    fn fetch(&self, url: Url) -> Result<Page, String> {
        let resp = self.open(url)?;
        let ctype = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();
        let html = ctype.is_empty() || ctype.contains("html");
        if !(html || ctype.starts_with("text/")) {
            return Err(format!("{UNREADABLE} ({ctype})"));
        }
        let mut body = Vec::new();
        resp.take(MAX_BYTES)
            .read_to_end(&mut body)
            .map_err(|_| CUT_OFF.to_string())?;
        let body = String::from_utf8_lossy(&body);
        Ok(if html {
            Page {
                title: page_title(&body),
                text: comparable(&html_text(&body)),
            }
        } else {
            Page {
                title: None,
                text: comparable(&body),
            }
        })
    }
}

impl SourceCheck for Verifier {
    fn check(&self, url: &str, quote: &str) -> Result<(), String> {
        self.confirm(url, quote).map(|_| ())
    }

    /// 확인하고, 원문 쪽의 제목(`<title>`)을 돌려준다. 두뇌가 댄 제목은 쓰지 않는다
    fn confirm(&self, url: &str, quote: &str) -> Result<crate::Confirmed, String> {
        let wanted = comparable(quote);
        let n = char_len(&wanted);
        if n < MIN_QUOTE_CHARS {
            return Err("인용 구절이 너무 짧습니다".into());
        }
        if char_len(quote) > MAX_QUOTE_CHARS {
            return Err("인용 구절이 너무 깁니다".into());
        }
        let url = Url::parse(url).map_err(|_| "주소가 올바르지 않습니다".to_string())?;
        allowed(&url, self.allow_local)?;
        let host = url.host_str().unwrap_or("").to_string();

        let page = self.page(url)?;
        if page.text.contains(&wanted) {
            let title = page.title.clone().unwrap_or(host);
            Ok(crate::Confirmed {
                facts: title.clone(),
                title: Some(title),
                ..Default::default()
            })
        } else {
            Err("인용 구절이 원문에 없습니다".into())
        }
    }
}

/// 오류 글에 주소 전체가 붙지 않게 종류만 남긴다
fn short(e: &reqwest::Error) -> &'static str {
    if e.is_timeout() {
        "시간 초과"
    } else if e.is_redirect() {
        "넘겨주기 거절"
    } else if e.is_connect() {
        "연결 실패"
    } else {
        "요청 실패"
    }
}

/// 열어도 되는 주소인가
pub(crate) fn allowed(url: &Url, allow_local: bool) -> Result<(), String> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err("http, https 주소만 엽니다".into());
    }
    if allow_local {
        return Ok(());
    }
    let local = match url.host() {
        None => true,
        Some(url::Host::Domain(d)) => {
            // `localhost.`처럼 끝에 점을 찍어도 같은 이름이다
            let d = d.trim_end_matches('.').to_ascii_lowercase();
            d == "localhost" || d.ends_with(".localhost") || d.ends_with(".local")
        }
        Some(url::Host::Ipv4(ip)) => is_local(IpAddr::V4(ip)),
        Some(url::Host::Ipv6(ip)) => is_local(IpAddr::V6(ip)),
    };
    if local {
        Err("사용자 컴퓨터 안쪽 주소는 열지 않습니다".into())
    } else {
        Ok(())
    }
}

pub(crate) fn is_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            v.is_loopback()
                || v.is_private()
                || v.is_link_local()
                || v.is_unspecified()
                || v.is_broadcast()
                || v.octets()[0] == 0
                // 100.64.0.0/10 (통신사 공유 주소)
                || (v.octets()[0] == 100 && (v.octets()[1] & 0xc0) == 64)
        }
        IpAddr::V6(v) => {
            if let Some(v4) = v.to_ipv4_mapped() {
                return is_local(IpAddr::V4(v4));
            }
            let first = v.segments()[0];
            v.is_loopback()
                || v.is_unspecified()
                || (first & 0xfe00) == 0xfc00 // 고유 로컬
                || (first & 0xffc0) == 0xfe80 // 링크 로컬
        }
    }
}

/// HTML에서 읽을 글만 남긴다. script, style, 주석은 버리고 태그 자리는 띄운다
/// 쪽의 `<title>` 글(공백 정리, 200자까지). 없으면 None
pub fn page_title(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let open = lower.find("<title")?;
    let start = open + lower[open..].find('>')? + 1;
    let end = start + lower[start..].find("</title")?;
    let t = decode_entities(&html[start..end]);
    let t = one_line(&t);
    let t: String = t.chars().take(200).collect();
    (!t.is_empty()).then_some(t)
}

pub fn html_text(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let mut out = String::with_capacity(html.len() / 2);
    let mut i = 0;
    while i < html.len() {
        let rest = &lower[i..];
        if rest.starts_with("<!--") {
            i += rest.find("-->").map(|e| e + 3).unwrap_or(rest.len());
        } else if rest.starts_with("<script") || rest.starts_with("<style") {
            let close = if rest.starts_with("<script") {
                "</script"
            } else {
                "</style"
            };
            i += rest.find(close).unwrap_or(rest.len());
            // 닫는 태그 자체는 아래 '<' 처리에서 넘긴다
            if i >= html.len() {
                break;
            }
            let r = &lower[i..];
            i += r.find('>').map(|e| e + 1).unwrap_or(r.len());
        } else if rest.starts_with('<') {
            i += rest.find('>').map(|e| e + 1).unwrap_or(rest.len());
            out.push(' ');
        } else {
            let next = rest.find('<').unwrap_or(rest.len());
            out.push_str(&decode_entities(&html[i..i + next]));
            i += next;
        }
    }
    out
}

/// 자주 쓰는 HTML 문자 참조만 푼다. 모르는 참조는 그대로 둔다(비교 꼴에서 글자로 남아 구절을 못 찾게 될 뿐이다)
fn decode_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        // 바이트로 찾는다. 글을 12바이트에서 자르면 한글 가운데일 수 있다
        let Some(semi) = rest.bytes().take(12).position(|b| b == b';') else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let name = &rest[1..semi];
        let ch = match name {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            _ => name
                .strip_prefix("#x")
                .or_else(|| name.strip_prefix("#X"))
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| name.strip_prefix('#').and_then(|d| d.parse().ok()))
                .and_then(char::from_u32),
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &rest[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// 비교 꼴: 글자와 숫자만 소문자로 남긴다
///
/// 숫자 둘레는 그대로 둔다: 소수점·자릿점(`4.5`와 `45`는 다르다), 부호(`-5`와 `5`), `%`,
/// 숫자 사이의 띄어쓰기·태그 경계(`<td>4</td><td>5</td>`는 `45`가 아니다).
/// 그래서 숫자가 바뀐 구절은 원문에서 찾지 못한다
pub fn comparable(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let next_is_digit = |i: usize| chars.get(i + 1).is_some_and(|c| c.is_ascii_digit());
    let mut out = String::with_capacity(s.len());
    for (i, &c) in chars.iter().enumerate() {
        let last_digit = out.chars().last().is_some_and(|l| l.is_ascii_digit());
        if c.is_alphanumeric() {
            out.extend(c.to_lowercase());
        } else if matches!(c, '.' | ',') && last_digit && next_is_digit(i) {
            out.push(c);
        } else if matches!(c, '-' | '\u{2212}' | '\u{2013}') && next_is_digit(i) {
            out.push('-');
        } else if c == '%' && last_digit {
            out.push('%');
        } else if c.is_whitespace() && last_digit {
            // 띄어쓰기 뒤 처음 보이는 글자가 숫자면 둘을 붙이지 않는다
            let after = chars[i..].iter().find(|c| !c.is_whitespace());
            if after.is_some_and(|c| c.is_ascii_digit()) && !out.ends_with(' ') {
                out.push(' ');
            }
        }
    }
    out
}

#[cfg(test)]
mod comparable_tests {
    use super::*;

    #[test]
    fn numbers_keep_their_shape() {
        let page = comparable(&html_text(
            "<p>Accuracy improved by 4.5%, not -3 or 1,000.</p><td>4</td><td>5%</td>",
        ));
        // 띄어쓰기, 대소문자, 쉼표 아닌 문장 부호는 달라도 된다
        assert!(page.contains(&comparable("accuracy  IMPROVED by 4.5 %")));
        assert!(page.contains(&comparable("not -3 or 1,000")));
        // 숫자가 바뀌면 찾지 못한다
        for bad in [
            "improved by 45%",
            "improved by 4,5%",
            "not 3 or",
            "or 1000",
            "accuracy 45%",
        ] {
            assert!(!page.contains(&comparable(bad)), "{bad}");
        }
        assert!(
            !page.contains(&comparable("45%")),
            "태그 경계는 숫자를 붙이지 않는다"
        );
        assert_eq!(comparable("−3.2"), comparable("-3.2"));
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;

    use super::*;

    /// (경로, 상태, content-type, 본문)을 계속 내주는 작은 서버. 주소를 돌려준다
    pub(crate) fn serve(routes: Vec<(&'static str, u16, &'static str, String)>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                let mut reader = BufReader::new(stream);
                let mut first = String::new();
                if reader.read_line(&mut first).is_err() {
                    continue;
                }
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).is_err() || line == "\r\n" || line.is_empty() {
                        break;
                    }
                }
                let path = first.split_whitespace().nth(1).unwrap_or("/").to_string();
                let (status, ctype, body) = routes
                    .iter()
                    .find(|r| r.0 == path)
                    .map(|r| (r.1, r.2, r.3.clone()))
                    .unwrap_or((404, "text/plain", "없음".into()));
                let extra = if status == 302 {
                    format!("location: {body}\r\n")
                } else {
                    String::new()
                };
                let resp = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: {ctype}\r\n{extra}content-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = reader.get_mut().write_all(resp.as_bytes());
            }
        });
        base
    }

    const PAGE: &str = "<html><head><style>p{}</style><script>var q = '숨은 구절';</script></head>\
        <body><!-- 주석 --><p>Lost in the <b>Middle</b>: language models &amp; long contexts \
        struggle to use information in the middle.</p><p>긴 문맥의 가운데 정보는 잘 쓰이지 않는다.</p></body></html>";

    fn local() -> Verifier {
        Verifier::allowing_local().unwrap()
    }

    #[test]
    fn finds_quote_across_tags_entities_and_spacing() {
        let base = serve(vec![("/a", 200, "text/html; charset=utf-8", PAGE.into())]);
        let v = local();
        let url = format!("{base}/a");
        assert_eq!(
            v.check(
                &url,
                "language models & long contexts struggle to use information"
            ),
            Ok(())
        );
        assert_eq!(v.check(&url, "Lost in the Middle: language models"), Ok(()));
        assert_eq!(v.check(&url, "긴 문맥의 가운데 정보는"), Ok(()));
    }

    #[test]
    fn rejects_missing_quote_and_hidden_text() {
        let base = serve(vec![("/a", 200, "text/html", PAGE.into())]);
        let v = local();
        let url = format!("{base}/a");
        assert!(v.check(&url, "models always use the middle well").is_err());
        // script 안의 글은 원문이 아니다
        assert!(v.check(&url, "var q = 숨은 구절").is_err());
    }

    #[test]
    fn rejects_links_that_do_not_open() {
        let base = serve(vec![
            ("/pdf", 200, "application/pdf", "%PDF".into()),
            ("/gone", 302, "text/plain", "/nowhere".into()),
        ]);
        let v = local();
        let quote = "language models struggle";
        let e = v.check(&format!("{base}/missing"), quote).unwrap_err();
        assert!(e.contains("404"), "{e}");
        assert!(v.check(&format!("{base}/pdf"), quote).is_err());
        assert!(v.check(&format!("{base}/gone"), quote).is_err());
        assert!(v.check("ftp://example.com/a", quote).is_err());
        assert!(v.check("주소 아님", quote).is_err());
    }

    /// 화면에 말하는 까닭은 확인하는 쪽이 실제로 남긴 글에서 나온다
    #[test]
    fn failures_have_a_kind_to_tell_the_user() {
        use crate::DropKind::{Closed, Format, Quote, Unchecked};
        let base = serve(vec![
            ("/pdf", 200, "application/pdf", "%PDF".into()),
            ("/a", 200, "text/html", PAGE.into()),
        ]);
        let v = local();
        let quote = "models always use the middle well";
        for (url, quote, kind) in [
            (format!("{base}/pdf"), quote, Format),
            (format!("{base}/missing"), quote, Closed),
            (format!("{base}/a"), quote, Quote),
            (format!("{base}/a"), "짧다", Quote),
            ("주소 아님".to_string(), quote, Unchecked),
        ] {
            let why = v.check(&url, quote).unwrap_err();
            let f = crate::SourceFailure { url, why };
            assert_eq!(f.kind(), kind, "{f:?}");
        }
    }

    /// `answer(몇 번째 요청인가, 경로)` → (상태, 머리 덧붙임, 본문). 요청 수를 센다
    fn serve_with(
        answer: impl Fn(usize, &str) -> (u16, &'static str, String) + Send + 'static,
    ) -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let asked = Arc::new(AtomicUsize::new(0));
        let count = asked.clone();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let n = count.fetch_add(1, Ordering::SeqCst);
                let mut r = BufReader::new(stream);
                let mut first = String::new();
                let _ = r.read_line(&mut first);
                let mut line = String::new();
                while r.read_line(&mut line).is_ok_and(|n| n > 2) {
                    line.clear();
                }
                let (status, extra, body) = answer(n, first.split(' ').nth(1).unwrap_or(""));
                let _ = write!(
                    r.get_mut(),
                    "HTTP/1.1 {status} X\r\ncontent-type: text/html\r\n{extra}content-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        (base, asked)
    }

    /// 같은 쪽은 한 번만 받는다. 열리지 않은 쪽도 다시 두드리지 않는다. 새 확인(자료 찾기)은 새로 받는다
    #[test]
    fn a_page_is_fetched_once_for_all_its_quotes() {
        let (base, asked) = serve_with(|_, path| match path {
            "/a" => (200, "", PAGE.into()),
            _ => (404, "", String::new()),
        });
        let v = local();
        let url = format!("{base}/a");
        assert!(!v.remembers(&url));
        assert_eq!(v.check(&url, "Lost in the Middle"), Ok(()));
        assert!(v.remembers(&url));
        assert_eq!(
            v.check(&format!("{url}#middle"), "긴 문맥의 가운데 정보는"),
            Ok(())
        );
        assert!(v.check(&url, "models always use the middle well").is_err());
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        for _ in 0..2 {
            let e = v.check(&format!("{base}/b"), "Lost in the Middle");
            assert!(e.unwrap_err().contains("404"));
        }
        assert_eq!(asked.load(Ordering::SeqCst), 2);
        // 물음표 뒤가 다르면 다른 쪽이다
        assert!(!v.remembers(&format!("{url}?p=2")));
        assert_eq!(local().check(&url, "Lost in the Middle"), Ok(()));
        assert_eq!(asked.load(Ordering::SeqCst), 3);
    }

    /// 잠깐 막힌 것이면 말한 만큼 기다렸다 받는다
    #[test]
    fn a_short_429_is_waited_out_once() {
        let (base, asked) = serve_with(|n, _| match n {
            0 => (429, "retry-after: 1\r\n", String::new()),
            _ => (200, "", PAGE.into()),
        });
        let start = Instant::now();
        assert_eq!(
            local().check(&format!("{base}/a"), "Lost in the Middle"),
            Ok(())
        );
        assert!(start.elapsed() >= Duration::from_secs(1));
        assert_eq!(asked.load(Ordering::SeqCst), 2);
    }

    /// 오래 기다리라거나 또 막으면 그만두고, 그때까지는 다른 쪽도 묻지 않는다. 자료 찾기에서도 지킨다
    #[test]
    fn a_long_or_repeated_429_rests_the_server() {
        for (wait, times) in [("retry-after: 60\r\n", 1), ("retry-after: 2\r\n", 2)] {
            let (base, asked) = serve_with(move |_, _| (429, wait, String::new()));
            let start = Instant::now();
            let v = local();
            for (v, path) in [(&v, "/a"), (&v, "/b"), (&local(), "/a")] {
                let why = v
                    .check(&format!("{base}{path}"), "Lost in the Middle")
                    .unwrap_err();
                assert!(why.contains("429"), "{why}");
                let f = crate::SourceFailure {
                    url: String::new(),
                    why,
                };
                assert_eq!(f.kind(), crate::DropKind::Closed);
            }
            assert_eq!(asked.load(Ordering::SeqCst), times, "{wait}");
            assert!(start.elapsed() < Duration::from_secs(5));
            // 다른 서버는 쉬지 않는다
            let other = serve(vec![("/a", 200, "text/html", PAGE.into())]);
            assert_eq!(v.check(&format!("{other}/a"), "Lost in the Middle"), Ok(()));
        }
    }

    #[test]
    fn follows_redirect_to_the_quote() {
        let base = serve(vec![
            ("/old", 302, "text/plain", "/a".into()),
            ("/a", 200, "text/html", PAGE.into()),
        ]);
        assert_eq!(
            local().check(&format!("{base}/old"), "Lost in the Middle"),
            Ok(())
        );
    }

    #[test]
    fn does_not_open_local_addresses() {
        let v = Verifier::new().unwrap();
        let quote = "language models struggle";
        for url in [
            "http://127.0.0.1:9/a",
            "http://localhost/a",
            "http://192.168.0.10/a",
            "http://10.1.2.3/a",
            "http://[::1]/a",
            "http://169.254.169.254/latest",
        ] {
            let e = v.check(url, quote).unwrap_err();
            assert!(e.contains("안쪽"), "{url}: {e}");
        }
    }

    #[test]
    fn short_quotes_are_not_evidence() {
        let v = local();
        assert!(v.check("https://example.com", "모델 · 문맥").is_err());
    }

    #[test]
    fn decodes_numeric_entities() {
        assert_eq!(
            decode_entities("a&#44;b&#x2C;c&unknown;d & e"),
            "a,b,c&unknown;d & e"
        );
    }

    #[test]
    fn entities_next_to_korean_do_not_panic() {
        for (html, text) in [
            ("R&amp;D 투자를 늘렸다", "R&D 투자를 늘렸다"),
            ("R&D 투자를 늘렸다", "R&D 투자를 늘렸다"),
            ("&#39;한국어&#39;는", "'한국어'는"),
            ("&ldquo;한국어 자료", "&ldquo;한국어 자료"),
            ("초&middot;중학교", "초&middot;중학교"),
            ("&copy; 한국방송공사", "&copy; 한국방송공사"),
            ("가나&", "가나&"),
            ("&가나다라마바사;", "&가나다라마바사;"),
        ] {
            assert_eq!(decode_entities(html), text);
        }
        // 글자가 어디에 놓이든
        for n in 0..14 {
            decode_entities(&format!("&{}한국어 자료", "a".repeat(n)));
        }
    }
}
