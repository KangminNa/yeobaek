//! 출처를 브라우저로 연다. 앱 창은 그대로 있다. 화면은 주소를 보내지 않고, 앱이 저장해 둔 카드의 주소만 연다.
//! 검색어로 검색 결과를 열 때도 화면은 낱말만 보내고 주소는 여기서 만든다.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use tauri::Url;

/// 주소를 기본 브라우저로 여는 명령. 주소는 인자 하나로 넘긴다(셸을 거치지 않는다)
const OPENER: &[&str] = if cfg!(target_os = "macos") {
    &["open"]
} else if cfg!(windows) {
    &["rundll32", "url.dll,FileProtocolHandler"]
} else {
    &["xdg-open"]
};
/// 여는 명령이 실패를 알릴 때까지 기다리는 시간. 그 뒤에도 돌고 있으면 열린 것으로 본다
const WAIT: Duration = Duration::from_secs(3);

/// http와 https만. 한글 주소는 브라우저가 읽는 꼴(`%EA…`)로 바꾼다
fn web(address: &str) -> Result<Url, String> {
    Url::parse(address.trim())
        .ok()
        .filter(|u| matches!(u.scheme(), "http" | "https"))
        .ok_or_else(|| "웹 주소가 아니라 열 수 없습니다".into())
}

pub(crate) fn browse(address: &str) -> Result<(), String> {
    run(OPENER, web(address)?.as_str())
}

/// 검색 결과를 여는 곳
const SEARCH: &str = "https://www.google.com/search";

/// 사용자가 누른 검색어로 기본 브라우저에 검색 결과를 연다. 사용자가 누를 때만 부른다
pub(crate) fn search(words: &str) -> Result<(), String> {
    let url = search_url(words)?;
    run(OPENER, url.as_str()).map_err(|_| "브라우저를 열지 못했습니다".into())
}

/// 자료원에 보내는 검색어처럼 짧게 자르고 이메일과 주소는 뺀다
fn search_url(words: &str) -> Result<Url, String> {
    let words = yeobaek_brain::scholar::search_terms(words);
    if words.is_empty() {
        return Err("검색할 낱말이 없습니다".into());
    }
    Url::parse_with_params(SEARCH, [("q", words)]).map_err(|e| e.to_string())
}

fn run(opener: &[&str], url: &str) -> Result<(), String> {
    launched(Command::new(opener[0]).args(&opener[1..]).arg(url))
        .map_err(|_| "브라우저를 열지 못했습니다. 주소를 복사해서 열어 주세요".into())
}

/// 다른 프로그램을 여는 명령을 띄우고, 실패를 알리는지 잠깐 본다
pub(crate) fn launched(command: &mut Command) -> std::io::Result<()> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let start = Instant::now();
    while start.elapsed() < WAIT {
        match child.try_wait()? {
            Some(s) if s.success() => return Ok(()),
            Some(_) => return Err(std::io::Error::other("여는 명령이 실패했다")),
            None => std::thread::sleep(Duration::from_millis(30)),
        }
    }
    // 연 프로그램이 이 명령에 붙어 도는 경우. 끝나면 거둔다
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_addresses_open() {
        for bad in [
            "file:///etc/passwd",
            "/서재/자료/논문.pdf",
            "본문",
            "javascript:alert(1)",
            "-a Calculator",
            "smb://server/share",
            "",
        ] {
            assert!(web(bad).is_err(), "{bad}");
        }
        assert_eq!(
            web(" https://ko.wikipedia.org/wiki/한국?a=1&b=$(x) ")
                .unwrap()
                .as_str(),
            "https://ko.wikipedia.org/wiki/%ED%95%9C%EA%B5%AD?a=1&b=$(x)"
        );
    }

    #[test]
    fn words_become_one_short_search() {
        let url = |w: &str| search_url(w).unwrap();
        assert_eq!(
            url(" 위치  인코딩 ").as_str(),
            "https://www.google.com/search?q=%EC%9C%84%EC%B9%98+%EC%9D%B8%EC%BD%94%EB%94%A9"
        );
        // 낱말이 주소의 다른 칸이나 다른 곳이 되지 않는다
        let odd = url("a&tbm=isch#x https://evil.example me@mail.example");
        assert_eq!(odd.host_str(), Some("www.google.com"));
        assert_eq!(
            odd.query_pairs().collect::<Vec<_>>(),
            [("q".into(), "a&tbm=isch#x".into())]
        );
        let long = url(&"낱말 ".repeat(50));
        assert_eq!(long.query_pairs().next().unwrap().1.split(' ').count(), 12);
        assert!(search_url("  ").is_err());
        assert!(search_url("me@mail.example").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_failing_opener_is_reported() {
        assert!(run(&["true"], "https://a.example").is_ok());
        assert!(run(&["false"], "https://a.example").is_err());
        assert!(run(&["yeobaek-no-such-command"], "https://a.example").is_err());
    }
}
