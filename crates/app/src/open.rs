//! 출처를 브라우저로 연다. 앱 창은 그대로 있다. 화면은 주소를 보내지 않고, 앱이 저장해 둔 카드의 주소만 연다.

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

fn run(opener: &[&str], url: &str) -> Result<(), String> {
    let failed = || "브라우저를 열지 못했습니다. 주소를 복사해서 열어 주세요".to_string();
    let mut child = Command::new(opener[0])
        .args(&opener[1..])
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| failed())?;
    let start = Instant::now();
    while start.elapsed() < WAIT {
        match child.try_wait() {
            Ok(Some(s)) if s.success() => return Ok(()),
            Ok(Some(_)) | Err(_) => return Err(failed()),
            Ok(None) => std::thread::sleep(Duration::from_millis(30)),
        }
    }
    // 브라우저가 이 명령에 붙어 도는 경우. 끝나면 거둔다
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

    #[cfg(unix)]
    #[test]
    fn a_failing_opener_is_reported() {
        assert!(run(&["true"], "https://a.example").is_ok());
        assert!(run(&["false"], "https://a.example").is_err());
        assert!(run(&["yeobaek-no-such-command"], "https://a.example").is_err());
    }
}
