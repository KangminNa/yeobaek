//! 자료원에 묻는 공통 길: 주소마다 정해진 간격, 429면 한 번만 다시, 크기 제한.

use std::collections::HashMap;
use std::io::Read;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use reqwest::Url;
use reqwest::blocking::{Client, Response};
use reqwest::header::HeaderValue;
use reqwest::redirect::Policy;

use crate::BrainError;

const TIMEOUT: Duration = Duration::from_secs(15);
const MAX_BYTES: u64 = 4 * 1024 * 1024;
/// 429(너무 잦음)면 `Retry-After`만큼 기다렸다 한 번만 다시 묻는다. 이보다 오래 기다리라면 다시 묻지 않고,
/// 그때가 될 때까지 새 물음도 보내지 않는다(부르는 쪽을 오래 세워 두지도, 서버의 말을 어기지도 않게)
pub(crate) const MAX_RETRY_WAIT: Duration = Duration::from_secs(5);

/// 서버가 터무니없이 긴 시간을 말해도 이만큼까지만 쉰다
const MAX_HOLD: Duration = Duration::from_secs(3600);

/// 장부에 "마지막 결과"로 남는 글이라 남은 초는 적지 않는다(나중에 보면 틀린 말이 된다)
const BUSY: &str = "자료 찾는 곳이 바쁩니다(HTTP 429)";

/// 공개된 쪽에 이 글이 있나. 없거나(404) 아직 옛 쪽이면 거짓이다
pub fn page_has(url: &str, text: &str) -> Result<bool, String> {
    let page = Fetch::new(url, Duration::ZERO).map_err(|e| e.to_string())?;
    let url = Url::parse(url).map_err(|e| e.to_string())?;
    Ok(page.get(url)?.is_some_and(|b| b.contains(text)))
}

/// 429: 이만큼 기다리라는 답
struct Busy(Duration);

/// 서버가 기다리라고 한 시간. 말하지 않았거나 날짜로 적었으면 1초로 본다
pub(crate) fn retry_after(resp: &Response) -> Duration {
    resp.headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map_or(Duration::from_secs(1), Duration::from_secs)
        .min(MAX_HOLD)
}

/// 주소 하나에 묻는 길. 같은 주소면 앱 안의 모두가 간격을 함께 센다
/// (두뇌의 찾기와 출처 확인이 따로 만든 것이라도 같은 곳을 한꺼번에 두드리지 않게)
pub(crate) struct Fetch {
    client: Client,
    base: String,
    gap: Duration,
    next: Arc<Mutex<Instant>>,
}

/// 주소 → 다음에 물어도 되는 때
fn gate(base: &str) -> Arc<Mutex<Instant>> {
    static GATES: OnceLock<Mutex<HashMap<String, Arc<Mutex<Instant>>>>> = OnceLock::new();
    let mut gates = GATES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    gates
        .entry(base.to_string())
        .or_insert_with(|| Arc::new(Mutex::new(Instant::now())))
        .clone()
}

impl Fetch {
    pub fn new(base: &str, gap: Duration) -> Result<Self, BrainError> {
        Self::with_redirects(base, gap, Policy::default())
    }

    pub fn with_redirects(base: &str, gap: Duration, policy: Policy) -> Result<Self, BrainError> {
        let base = base.trim_end_matches('/').to_string();
        let client = Client::builder()
            .timeout(TIMEOUT)
            .redirect(policy)
            .user_agent(concat!("yeobaek/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| BrainError::Unavailable(e.to_string()))?;
        Ok(Self {
            client,
            next: gate(&base),
            base,
            gap,
        })
    }

    pub fn url(&self, path: &str) -> Result<Url, String> {
        Url::parse(&format!("{}{path}", self.base)).map_err(|e| e.to_string())
    }

    /// 간격을 지켜 묻는다(잠금이 곧 "한 번에 하나"). 본문을 돌려준다. 404는 `Ok(None)`
    pub fn get(&self, url: Url) -> Result<Option<String>, String> {
        let body = self.get_bytes(url, None)?;
        Ok(body.map(|b| String::from_utf8_lossy(&b).into_owned()))
    }

    /// 바이트 그대로. `header`는 키를 싣는 (이름, 값)
    pub fn get_bytes(
        &self,
        url: Url,
        header: Option<(&str, String)>,
    ) -> Result<Option<Vec<u8>>, String> {
        let mut next = self.next.lock().map_err(|_| "색인 잠금".to_string())?;
        let mut retried = false;
        loop {
            let wait = next.saturating_duration_since(Instant::now());
            if wait > MAX_RETRY_WAIT {
                return Err(BUSY.into());
            }
            std::thread::sleep(wait);
            let result = self.get_once(url.clone(), header.as_ref());
            *next = Instant::now() + self.gap;
            match result {
                Err(Busy(wait)) => {
                    let wait = wait.max(self.gap);
                    *next = Instant::now() + wait;
                    if retried || wait > MAX_RETRY_WAIT {
                        return Err(BUSY.into());
                    }
                    retried = true;
                }
                Ok(r) => return r,
            }
        }
    }

    fn get_once(
        &self,
        url: Url,
        header: Option<&(&str, String)>,
    ) -> Result<Result<Option<Vec<u8>>, String>, Busy> {
        let mut req = self.client.get(url);
        if let Some((name, value)) = header {
            let Ok(mut v) = HeaderValue::from_str(value) else {
                return Ok(Err("키에 쓸 수 없는 글자가 있습니다".into()));
            };
            v.set_sensitive(true);
            req = req.header(*name, v);
        }
        let resp = match req.send() {
            Ok(r) => r,
            Err(e) if e.is_timeout() => return Ok(Err("시간 초과".into())),
            Err(e) if e.is_redirect() => return Ok(Err("넘겨주기 거절".into())),
            Err(_) => return Ok(Err("연결 실패".into())),
        };
        let status = resp.status();
        if status.as_u16() == 429 {
            return Err(Busy(retry_after(&resp)));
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
        Ok(Ok(Some(body)))
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    /// 오래 기다리라는 답이면 바로 돌아오고, 그동안은 묻지도 않는다
    #[test]
    fn long_retry_after_is_obeyed_without_asking_again() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let asked = Arc::new(AtomicUsize::new(0));
        let count = asked.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                count.fetch_add(1, Ordering::SeqCst);
                let mut r = BufReader::new(stream);
                let mut line = String::new();
                while r.read_line(&mut line).is_ok_and(|n| n > 2) {
                    line.clear();
                }
                let _ = r.get_mut().write_all(
                    b"HTTP/1.1 429 X\r\nretry-after: 30\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
                );
            }
        });
        let f = Fetch::new(&base, Duration::from_millis(1)).unwrap();
        let start = Instant::now();
        for _ in 0..2 {
            let e = f.get(f.url("/x").unwrap()).unwrap_err();
            assert!(e.contains("429"), "{e}");
        }
        assert!(start.elapsed() < Duration::from_secs(4));
        assert_eq!(asked.load(Ordering::SeqCst), 1);
    }

    /// 아직 없는 쪽(404)과 옛 쪽은 "아니다"이고, 물을 때 이름이나 연락처를 싣지 않는다
    #[test]
    fn a_page_is_there_only_with_the_new_text() {
        let no = String::new;
        let (url, got) = crate::fake_http::serve(vec![
            (404, no(), "없음".into()),
            (200, no(), "<p>옛 판 a1</p>".into()),
            (200, no(), "<p>새 판 b2</p>".into()),
        ]);
        let page = format!("{url}/2026-12-29/");
        let seen: Vec<_> = (0..3).map(|_| page_has(&page, "b2").unwrap()).collect();
        assert_eq!(seen, [false, false, true]);
        for g in got.join().unwrap() {
            let agent = g.header("user-agent").unwrap();
            assert_eq!(agent, concat!("yeobaek/", env!("CARGO_PKG_VERSION")));
        }
    }
}
