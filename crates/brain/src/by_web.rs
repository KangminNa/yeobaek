//! 자료원을 웹으로 찾기: 앱의 찾기 도구를 받지 못하는 두뇌(Claude Code)가 자기 웹 도구로 자료원의 검색 주소를 연다.
//!
//! - 켜 두었고 오늘 횟수가 남은 곳의 주소만 알려준다. 끈 곳은 주소를 막는다(부탁이 아니라 도구가 거절한다).
//! - 키가 필요한 등록한 곳은 알려주지 않는다. 키를 AI에게 보여주지 않는다.
//! - 연 주소를 보고 장부에 찾기로 센다. 찾은 것은 웹 검색으로 찾은 것과 똑같이 출처 확인을 지난다.

use reqwest::Url;

use crate::custom::Custom;
use crate::reference::{INDICATORS, YEARS};
use crate::sources::{ARXIV, CROSSREF, Call, OPENLIBRARY, Registry, WIKIPEDIA, WORLDBANK, info};

/// 검색 주소: 자료원, 여는 주소, 무엇이 있고 카드의 url에 무엇을 적나
const SEARCH: [(&str, &str, &str); 6] = [
    (
        CROSSREF,
        "https://api.crossref.org/works?rows=5&select=DOI,title,abstract,issued&query.bibliographic={q}",
        "심사받은 논문. 영어로 찾는다. url은 https://doi.org/ 뒤에 DOI를 붙인다. 초록이 없으면 쓰지 않는다",
    ),
    (
        ARXIV,
        "https://export.arxiv.org/api/query?max_results=5&search_query=all:{q}",
        "논문 초고(과학, 컴퓨터). 영어로 찾는다. url은 그 논문의 arxiv.org/abs 주소",
    ),
    (
        WIKIPEDIA,
        "https://ko.wikipedia.org/w/api.php?action=query&format=json&generator=search&gsrlimit=5&prop=extracts|info&inprop=url&exintro=1&explaintext=1&gsrsearch={q}",
        "뜻과 배경. url은 그 글의 fullurl. 자세한 것은 그 쪽을 연다",
    ),
    (
        WIKIPEDIA,
        "https://en.wikipedia.org/w/api.php?action=query&format=json&generator=search&gsrlimit=5&prop=extracts|info&inprop=url&exintro=1&explaintext=1&gsrsearch={q}",
        "영어 위키백과. 한국어 글에 없을 때",
    ),
    (
        OPENLIBRARY,
        "https://openlibrary.org/search.json?limit=5&fields=key,title,author_name,first_publish_year&q={q}",
        "책. url은 https://openlibrary.org 뒤에 key를 붙인다. 그 쪽을 열어 거기서 quote를 옮긴다",
    ),
    (
        WORLDBANK,
        "https://api.worldbank.org/v2/country/{나라}/indicator/{지표}?format=json&mrnev={해}",
        "나라별 통계",
    ),
];

/// 끈 자료원에서 막을 주소(WebFetch는 이름이 꼭 같은 곳만 막는다)
const HOSTS: [(&str, &[&str]); 5] = [
    (CROSSREF, &["api.crossref.org", "search.crossref.org"]),
    (ARXIV, &["arxiv.org", "www.arxiv.org", "export.arxiv.org"]),
    (
        WIKIPEDIA,
        &[
            "ko.wikipedia.org",
            "en.wikipedia.org",
            "ko.m.wikipedia.org",
            "en.m.wikipedia.org",
        ],
    ),
    (OPENLIBRARY, &["openlibrary.org", "www.openlibrary.org"]),
    (WORLDBANK, &["api.worldbank.org", "data.worldbank.org"]),
];

/// 지시문에 덧붙일 글. 찾을 수 있는 자료원이 없으면 빈 글
pub(crate) fn note(sources: &Registry) -> String {
    let ready = |id: &str| sources.allow(id, Call::Search).is_ok();
    let mut spots: Vec<String> = SEARCH
        .iter()
        .filter(|(id, ..)| ready(id))
        .map(|(id, url, about)| {
            let name = info(id).map_or(*id, |i| i.name);
            let url = url.replace("{해}", &YEARS.to_string());
            format!("- {name}: {url}\n  {about}{}", figures_help(id))
        })
        .collect();
    spots.extend(
        sources
            .customs()
            .iter()
            .filter(|(id, c)| ready(id) && open_to_ai(c))
            .map(|(_, c)| format!("- 사용자가 등록한 곳 \"{}\": {}", c.name, c.url)),
    );
    if spots.is_empty() {
        return String::new();
    }
    format!(
        "\n\n자료원: 아래는 사용자가 켜 둔 자료원의 검색 주소다. 글 종류와 찾을 것에 맞는 곳을 골라 웹 검색보다 먼저 WebFetch로 연다.\n\
- 한 번에 모두 합쳐 네 번까지 연다. 맞는 곳이 없거나 찾은 것이 모자라면 웹 검색으로 찾는다.\n\
- {{q}}에는 짧은 검색어(낱말 여섯 개까지)를 넣는다. 본문 문장을 넣지 않는다.\n\
- WebFetch의 prompt에는 결과마다 제목, 주소, 그리고 쓸 만한 원문 구절 하나를 120자 안에서 한 글자도 바꾸지 말고 옮기라고 적는다.\n\
- 그 구절을 quote로 쓴다. 잘린 곳의 '...'이나 앞뒤 따옴표는 뺀다. 떨어진 구절을 잇지 않는다.\n{}",
        spots.join("\n")
    )
}

fn figures_help(id: &str) -> String {
    if id != WORLDBANK {
        return String::new();
    }
    let list: Vec<String> = INDICATORS
        .iter()
        .map(|(id, name)| format!("{id} {name}"))
        .collect();
    format!(
        ". 나라는 KR, US, WLD(세계)처럼 적는다. 카드의 url은 연 주소 그대로, quote는 \"2024: 0.748\"처럼 해와 값을 받은 그대로 적는다. 지표: {}",
        list.join(", ")
    )
}

/// 주소를 AI에게 보여줘도 되는 등록인가: 검색어 자리가 있고, 키가 필요 없고, 주소에 키처럼 보이는 것이 없다
pub fn open_to_ai(c: &Custom) -> bool {
    if c.needs_key() || !c.url.contains("{q}") {
        return false;
    }
    let Ok(url) = Url::parse(&c.url.replace("{q}", "")) else {
        return false;
    };
    let hidden = |s: &str| {
        s.len() >= 16
            && s.bytes().any(|b| b.is_ascii_digit())
            && s.bytes().any(|b| b.is_ascii_alphabetic())
    };
    let named = |k: &str| matches!(k.to_ascii_lowercase().as_str(), "appid" | "auth" | "app_id");
    !url.path().split('/').any(hidden)
        && !url
            .query_pairs()
            .any(|(k, v)| hidden(&v) || (named(&k) && !v.is_empty()))
}

/// 막을 주소의 이름들: 끈 자료원
pub(crate) fn blocked(sources: &Registry) -> Vec<String> {
    let mut out: Vec<String> = HOSTS
        .iter()
        .filter(|(id, _)| !sources.config(id).on)
        .flat_map(|(_, hosts)| hosts.iter().map(|h| h.to_string()))
        .collect();
    out.extend(
        sources
            .customs()
            .iter()
            .filter(|(id, _)| !sources.config(id).on)
            .filter_map(|(_, c)| c.host()),
    );
    out.sort();
    out.dedup();
    out
}

/// 이 주소가 어느 자료원에서 찾은 것인가. 자료원의 글 하나를 연 것은 찾기가 아니다
pub(crate) fn searched(sources: &Registry, url: &str) -> Option<String> {
    let at = |u: &str| {
        let u = Url::parse(u).ok()?;
        Some((u.host_str()?.to_ascii_lowercase(), u.path().to_string()))
    };
    let (host, path) = at(url)?;
    let own = SEARCH.iter().find(|(id, u, _)| {
        at(u).is_some_and(|(h, p)| {
            h == host
                && if *id == WORLDBANK {
                    path.starts_with("/v2/")
                } else {
                    p == path
                }
        })
    });
    if let Some((id, ..)) = own {
        return Some(id.to_string());
    }
    sources
        .customs()
        .into_iter()
        .filter(|(_, c)| open_to_ai(c))
        .find(|(_, c)| {
            let fixed = c.url.split("{q}").next().unwrap_or("");
            url.starts_with(fixed) || at(&c.url).is_some_and(|x| x == (host.clone(), path.clone()))
        })
        .map(|(id, _)| id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::custom::tests::custom;
    use crate::sources::SourceConfig;

    fn registry() -> Registry {
        let r = Registry::default();
        let mut keyed = custom("https://keyed.example/s?q={q}");
        keyed.header = Some("X-Key".into());
        r.set_customs(
            [
                ("open", custom("https://open.example/find?type=blog&q={q}")),
                ("keyed", keyed),
                (
                    "hidden",
                    custom("https://hidden.example/0123456789abcdef0123/s?q={q}"),
                ),
                ("feed", custom("https://feed.example/rss")),
            ]
            .map(|(id, c)| (id.to_string(), c))
            .into(),
        );
        r
    }

    fn off(ids: &[&str]) -> crate::sources::Sources {
        let c = SourceConfig {
            on: false,
            ..Default::default()
        };
        ids.iter().map(|id| (id.to_string(), c)).collect()
    }

    #[test]
    fn only_sources_that_are_on_and_need_no_key_are_told() {
        let r = registry();
        let all = note(&r);
        for host in [
            "api.crossref.org",
            "export.arxiv.org",
            "ko.wikipedia.org",
            "openlibrary.org",
            "api.worldbank.org",
            "open.example",
        ] {
            assert!(all.contains(host), "{host}");
        }
        for secret in ["keyed.example", "hidden.example", "feed.example"] {
            assert!(!all.contains(secret), "{secret}");
        }
        assert!(blocked(&r).is_empty());

        r.configure(off(&[ARXIV, WIKIPEDIA, "open"]));
        let some = note(&r);
        assert!(some.contains("api.crossref.org") && !some.contains("wikipedia"));
        assert!(!some.contains("arxiv.org") && !some.contains("open.example"));
        let b = blocked(&r);
        for host in ["export.arxiv.org", "ko.wikipedia.org", "open.example"] {
            assert!(b.contains(&host.to_string()), "{host}");
        }

        r.configure(off(&[
            CROSSREF,
            ARXIV,
            WIKIPEDIA,
            OPENLIBRARY,
            WORLDBANK,
            "open",
        ]));
        assert_eq!(note(&r), "");
    }

    #[test]
    fn a_source_that_used_up_the_day_is_not_told() {
        let r = registry();
        let one = SourceConfig {
            per_day: 1,
            ..Default::default()
        };
        r.configure([(ARXIV.to_string(), one)].into());
        assert!(note(&r).contains("arxiv.org/api"));
        r.record(ARXIV, Call::Search, None);
        assert!(!note(&r).contains("arxiv.org/api"));
        assert!(blocked(&r).is_empty(), "이미 찾은 논문은 열 수 있다");
    }

    #[test]
    fn searches_are_told_from_pages() {
        let r = registry();
        let id = |u: &str| searched(&r, u);
        for (url, want) in [
            (
                "https://api.crossref.org/works?query.bibliographic=a",
                CROSSREF,
            ),
            (
                "https://export.arxiv.org/api/query?search_query=all:a",
                ARXIV,
            ),
            (
                "https://ko.wikipedia.org/w/api.php?gsrsearch=%EA%B0%80",
                WIKIPEDIA,
            ),
            ("https://openlibrary.org/search.json?q=a", OPENLIBRARY),
            (
                "https://api.worldbank.org/v2/country/KR/indicator/SP.POP.TOTL?format=json",
                WORLDBANK,
            ),
            ("https://open.example/find?q=a&type=blog", "open"),
        ] {
            assert_eq!(id(url).as_deref(), Some(want), "{url}");
        }
        for url in [
            "https://ko.wikipedia.org/wiki/%EA%B0%80",
            "https://arxiv.org/abs/2307.03172",
            "https://open.example/post/1",
            "https://keyed.example/s?q=a",
            "글",
        ] {
            assert_eq!(id(url), None, "{url}");
        }
    }
}
