//! 글 끝에 다는 후원 링크. 돈은 적은 서비스로 바로 가고 여백은 끼지 않는다: 결제도, 금액도, 누가 냈는지도 모른다.
//!
//! 주소를 바꾸거나 지우면 전에 올린 글까지 고친다([`put`]). 옛 주소로 돈이 가면 안 된다.

use tauri::Url;

use crate::convert::html::esc;

const CHARS: usize = 300;

/// 적은 주소를 확인한다. 비었으면 후원을 받지 않는 것이다
pub fn tidy(address: &str) -> Result<String, String> {
    let a = address.trim();
    if a.is_empty() {
        return Ok(String::new());
    }
    link(a).map(String::from).ok_or_else(|| {
        "후원 주소는 https로 시작하는 웹 주소여야 합니다. 예: https://github.com/sponsors/아이디"
            .into()
    })
}

/// 누르면 돈을 보내는 곳이 된다. 보이는 이름과 가는 곳이 다를 수 있는 꼴(`이름@주소`, 숫자 주소, 포트)은 받지 않는다
fn link(a: &str) -> Option<Url> {
    let full = if a.contains("://") {
        a.to_string()
    } else {
        format!("https://{a}")
    };
    let url = Url::parse(&full).ok()?;
    let host = url.host_str()?;
    let named = host.contains('.') && host.parse::<std::net::Ipv4Addr>().is_err();
    let plain = url.username().is_empty() && url.password().is_none() && url.port().is_none();
    (url.scheme() == "https" && named && plain && url.as_str().len() <= CHARS).then_some(url)
}

/// 글 끝에 붙는 것. 어디로 가는지 함께 보인다. 손으로 고친 설정의 틀린 주소는 링크가 되지 않는다
pub fn html(address: &str) -> String {
    let Some(url) = link(address) else {
        return String::new();
    };
    let host = url.host_str().unwrap_or_default();
    format!(
        "<footer><a href=\"{}\">이 글 후원하기</a> <span>{}</span></footer>\n",
        esc(url.as_str()),
        esc(host.strip_prefix("www.").unwrap_or(host))
    )
}

/// 올린 글의 후원 링크를 바꿔 단다. 본문은 글자를 바꿔 쓴 것이라 이 꼬리표들은 하나뿐이다
pub fn put(page: &str, html: &str) -> String {
    let bare = page
        .split_once("<footer>")
        .and_then(|(a, rest)| Some(format!("{a}{}", rest.split_once("</footer>\n")?.1)))
        .unwrap_or_else(|| page.into());
    match bare.rsplit_once("</article>") {
        Some((a, b)) => format!("{a}{html}</article>{b}"),
        None => bare,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_https_addresses_become_links() {
        let ok = |a: &str| tidy(a).unwrap();
        assert_eq!(ok("  "), "");
        assert_eq!(
            ok(" github.com/sponsors/kim "),
            "https://github.com/sponsors/kim"
        );
        assert_eq!(
            ok("https://a.example/?q=1&b=2#c"),
            "https://a.example/?q=1&b=2#c"
        );
        for bad in [
            "http://a.example/",
            "javascript://a.example/%0aalert(1)",
            "javascript:alert(1)",
            "supertoss://send?amount=1",
            "https://github.com@a.example/",
            "kim@a.example",
            "https://127.0.0.1/",
            "123456789012",
            "1234567",
            "https://[::1]/",
            "https://a.example:8443/",
            "https://localhost/",
            "은행 123-45-678",
            &format!("https://a.example/{}", "a".repeat(300)),
        ] {
            assert!(tidy(bad).is_err(), "{bad}");
            assert_eq!(html(bad), "", "{bad}");
        }
    }

    #[test]
    fn a_link_is_put_changed_and_taken_away() {
        let page = "<article>\n<p>글 &lt;footer&gt;</p>\n</article>\n<aside>기록</aside>";
        let one = put(page, &html("https://www.a.example/x?a=1&b=\"2"));
        assert!(one.contains("<footer><a href=\"https://www.a.example/x?a=1&amp;b=%222\">이 글 후원하기</a> <span>a.example</span></footer>\n</article>\n<aside>"), "{one}");
        let two = put(&one, &html("https://b.example/"));
        assert!(two.contains("https://b.example/") && !two.contains("a.example"));
        assert_eq!(put(&two, ""), page);
    }
}
