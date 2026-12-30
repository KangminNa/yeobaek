//! 논문이 아닌 자료원: 백과(위키백과), 책(Open Library), 통계(세계은행). 모두 키 없이 쓴다.
//!
//! - 두뇌가 도구로 부르고, 보내는 것은 짧은 검색어나 (지표, 나라)뿐이다. 사용자의 글은 가지 않는다.
//! - 부를 때마다 [`Registry::call`]을 지난다(켜졌나, 하루 횟수, 장부).
//! - 받은 기록([`Entry`])을 확인할 때까지 들고 있다가 인용 구절을 그 글과 맞춰 본다. 백과는 글 안의 구절이면 되고,
//!   책·통계는 한 줄 전체여야 한다. 숫자만 떼어 다른 나라나 다른 해의 것처럼 쓰지 못하게 하려는 것이다.
//!
//! 네이버 검색은 약관이 저장과 AI 입력을 막아 넣지 않았다. KOSIS는 인증키가 있어야 해서 아직 없다.

use std::sync::Arc;
use std::time::Duration;

use reqwest::Url;
use serde_json::Value;
use yeobaek_core::text::one_line;

use crate::fetch::Fetch;
use crate::scholar::search_terms;
use crate::sources::{self, Call, Registry};
use crate::verify::{MAX_QUOTE_CHARS, MIN_QUOTE_CHARS, comparable};
use crate::{BrainError, custom};

/// 한 번에 돌려주는 기록 수
const ENTRIES: usize = 4;
/// 두뇌에게 돌려주는 글 길이
const TEXT_CHARS: usize = 1_500;
/// 통계는 값이 있는 최근 몇 해
pub(crate) const YEARS: usize = 10;

const WIKI_KO: &str = "https://ko.wikipedia.org";
const WIKI_EN: &str = "https://en.wikipedia.org";
const OPENLIBRARY: &str = "https://openlibrary.org";
const WORLDBANK: &str = "https://api.worldbank.org";

/// 찾은 기록 하나
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub source: String,
    pub url: String,
    pub title: String,
    /// 인용할 수 있는 글
    pub text: String,
    /// 한 줄 전체를 옮겨야 하나(값을 담은 기록). 아니면 글 안의 구절이면 된다
    pub whole_line: bool,
}

impl Entry {
    /// 이 기록에 있는 구절인가
    pub fn quoted(&self, quote: &str) -> Result<(), String> {
        let wanted = comparable(quote);
        let n = yeobaek_core::text::char_len(&wanted);
        if n < MIN_QUOTE_CHARS {
            return Err("인용 구절이 너무 짧습니다".into());
        }
        if yeobaek_core::text::char_len(quote) > MAX_QUOTE_CHARS {
            return Err("인용 구절이 너무 깁니다".into());
        }
        if !self.whole_line {
            if comparable(&self.text).contains(&wanted) {
                return Ok(());
            }
            return Err("인용 구절이 원문에 없습니다".into());
        }
        if self.text.lines().any(|l| comparable(l) == wanted) {
            Ok(())
        } else {
            Err("기록의 한 줄을 그대로 옮긴 구절이 아닙니다".into())
        }
    }
}

/// 찾을 곳
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    WikipediaKo,
    WikipediaEn,
    Books,
}

impl Place {
    pub const ALL: [Place; 3] = [Place::WikipediaKo, Place::WikipediaEn, Place::Books];

    fn about(self) -> &'static str {
        match self {
            Place::WikipediaKo => "한국어 위키백과. 뜻과 배경",
            Place::WikipediaEn => "영어 위키백과. 뜻과 배경",
            Place::Books => {
                "책 목록. 제목·지은이·처음 나온 해만 있으니 읽어 볼 책을 알릴 때만 쓰고 내용을 짐작하지 않는다"
            }
        }
    }

    /// 두뇌에게 보내는 이름
    pub fn name(self) -> &'static str {
        match self {
            Place::WikipediaKo => "wikipedia_ko",
            Place::WikipediaEn => "wikipedia_en",
            Place::Books => "books",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.name() == s)
    }

    fn source(self) -> &'static str {
        match self {
            Place::WikipediaKo | Place::WikipediaEn => sources::WIKIPEDIA,
            Place::Books => sources::OPENLIBRARY,
        }
    }
}

/// 두뇌에게 알리는 찾을 곳
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spot {
    pub name: String,
    pub about: String,
}

/// 고를 수 있는 세계은행 지표. 말로 찾는 길이 API에 없어서 글에 자주 쓰이는 것만 둔다
pub const INDICATORS: [(&str, &str); 15] = [
    ("SP.POP.TOTL", "인구"),
    ("SP.POP.65UP.TO.ZS", "65세 이상 인구 비율(%)"),
    ("SP.DYN.TFRT.IN", "합계출산율"),
    ("SP.DYN.LE00.IN", "기대수명"),
    ("SP.URB.TOTL.IN.ZS", "도시 인구 비율(%)"),
    ("NY.GDP.MKTP.CD", "국내총생산(달러)"),
    ("NY.GDP.PCAP.CD", "1인당 국내총생산(달러)"),
    ("NY.GDP.MKTP.KD.ZG", "경제성장률(%)"),
    ("FP.CPI.TOTL.ZG", "소비자물가 상승률(%)"),
    ("SL.UEM.TOTL.ZS", "실업률(%)"),
    ("SE.XPD.TOTL.GD.ZS", "교육 재정(GDP 대비 %)"),
    ("SH.XPD.CHEX.GD.ZS", "의료비(GDP 대비 %)"),
    ("AG.LND.FRST.ZS", "산림 면적 비율(%)"),
    ("IT.NET.USER.ZS", "인터넷 이용자 비율(%)"),
    ("SI.POV.GINI", "지니계수"),
];

/// 백과, 책, 통계를 찾는다
pub trait Finder: Send + Sync {
    /// 지금 찾을 수 있는 곳(껐거나 오늘 횟수를 다 쓴 곳은 뺀다)
    fn places(&self) -> Vec<Spot>;
    fn statistics_ready(&self) -> bool;
    /// `place`는 [`Spot::name`]
    fn search(&self, place: &str, query: &str) -> Result<Vec<Entry>, String>;
    fn statistics(&self, indicator: &str, country: &str) -> Result<Vec<Entry>, String>;
}

pub struct References {
    wiki_ko: Fetch,
    wiki_en: Fetch,
    books: Fetch,
    stats: Fetch,
    sources: Arc<Registry>,
    /// 등록한 곳이 이 컴퓨터 안쪽이어도 부른다(시험용)
    allow_local: bool,
}

impl References {
    pub fn new() -> Result<Self, BrainError> {
        Self::with(
            [WIKI_KO, WIKI_EN, OPENLIBRARY, WORLDBANK],
            sources::shared(),
        )
    }

    fn with([ko, en, books, stats]: [&str; 4], sources: Arc<Registry>) -> Result<Self, BrainError> {
        // Open Library는 이름을 밝히지 않은 요청을 1초에 한 번까지 받는다. 나머지도 그에 맞춰 천천히 묻는다
        let gap = Duration::from_secs(1);
        Ok(Self {
            wiki_ko: Fetch::new(ko, gap)?,
            wiki_en: Fetch::new(en, gap)?,
            books: Fetch::new(books, gap)?,
            stats: Fetch::new(stats, gap)?,
            sources,
            allow_local: false,
        })
    }

    /// 직접 등록한 곳. 키는 부를 때 키체인에서 꺼낸다
    fn custom(&self, id: &str, query: &str, call: Call) -> Result<Vec<Entry>, String> {
        self.custom_with(id, call, |c, key| {
            custom::search(id, c, key, query, self.allow_local)
        })
    }

    fn custom_with(
        &self,
        id: &str,
        call: Call,
        f: impl FnOnce(&custom::Custom, Option<&crate::keys::Secret>) -> Result<Vec<Entry>, String>,
    ) -> Result<Vec<Entry>, String> {
        let c = self.sources.custom(id).ok_or("찾을 곳이 목록에 없습니다")?;
        self.sources.call(id, call, || {
            let key = if c.needs_key() {
                self.sources.key(id)?
            } else {
                None
            };
            f(&c, key.as_ref())
        })
    }

    fn wikipedia(&self, at: &Fetch, query: &str) -> Result<Vec<Entry>, String> {
        let mut url = at.url("/w/api.php")?;
        url.query_pairs_mut().extend_pairs([
            ("action", "query"),
            ("format", "json"),
            ("formatversion", "2"),
            ("generator", "search"),
            ("gsrsearch", query),
            ("gsrlimit", &ENTRIES.to_string()),
            ("prop", "extracts|info|pageprops"),
            ("exintro", "1"),
            ("explaintext", "1"),
            ("exlimit", "max"),
            ("inprop", "url"),
            ("ppprop", "disambiguation"),
        ]);
        wikipedia_entries(&json(at.get(url)?)?)
    }

    fn openlibrary(&self, query: &str) -> Result<Vec<Entry>, String> {
        let mut url = self.books.url("/search.json")?;
        url.query_pairs_mut().extend_pairs([
            ("q", query),
            ("fields", "key,title,author_name,first_publish_year"),
            ("limit", &ENTRIES.to_string()),
        ]);
        book_entries(&json(self.books.get(url)?)?)
    }

    fn worldbank(&self, indicator: &str, country: &str) -> Result<Vec<Entry>, String> {
        let mut url = self
            .stats
            .url(&format!("/v2/country/{country}/indicator/{indicator}"))?;
        url.query_pairs_mut()
            .extend_pairs([("format", "json"), ("mrnev", &YEARS.to_string())]);
        statistics_entry(&json(self.stats.get(url)?)?, indicator).map(|e| e.into_iter().collect())
    }
}

impl Finder for References {
    fn places(&self) -> Vec<Spot> {
        let ready = |id: &str| self.sources.allow(id, Call::Search).is_ok();
        Place::ALL
            .into_iter()
            .filter(|p| ready(p.source()))
            .map(|p| Spot {
                name: p.name().into(),
                about: p.about().into(),
            })
            .chain(
                self.sources
                    .customs()
                    .into_iter()
                    .filter(|(id, _)| ready(id))
                    .map(|(id, c)| Spot {
                        name: id,
                        about: format!("사용자가 등록한 곳 \"{}\"", c.name),
                    }),
            )
            .collect()
    }

    fn statistics_ready(&self) -> bool {
        self.sources.allow(sources::WORLDBANK, Call::Search).is_ok()
    }

    fn search(&self, place: &str, query: &str) -> Result<Vec<Entry>, String> {
        let q = search_terms(query);
        if q.is_empty() {
            return Err("검색어가 비었습니다".into());
        }
        let Some(p) = Place::parse(place) else {
            return self.custom(place, &q, Call::Search);
        };
        self.sources.call(p.source(), Call::Search, || match p {
            Place::WikipediaKo => self.wikipedia(&self.wiki_ko, &q),
            Place::WikipediaEn => self.wikipedia(&self.wiki_en, &q),
            Place::Books => self.openlibrary(&q),
        })
    }

    fn statistics(&self, indicator: &str, country: &str) -> Result<Vec<Entry>, String> {
        if !INDICATORS.iter().any(|(id, _)| *id == indicator) {
            return Err("목록에 없는 지표입니다".into());
        }
        let country = country.trim();
        if !(2..=3).contains(&country.len()) || !country.chars().all(|c| c.is_ascii_alphabetic()) {
            return Err("나라는 ISO 부호(KOR, USA, 세계는 WLD)로 적습니다".into());
        }
        self.sources.call(sources::WORLDBANK, Call::Search, || {
            self.worldbank(indicator, country)
        })
    }
}

fn json(body: Option<String>) -> Result<Value, String> {
    serde_json::from_str(&body.ok_or("HTTP 404")?).map_err(|_| "답을 읽지 못했습니다".into())
}

fn wikipedia_entries(v: &Value) -> Result<Vec<Entry>, String> {
    if !v["error"].is_null() {
        return Err("자료 찾는 곳이 오류를 돌려주었습니다".into());
    }
    let mut pages: Vec<&Value> = v["query"]["pages"]
        .as_array()
        .map(|p| p.iter().collect())
        .unwrap_or_default();
    // 답은 쪽 번호 순서로 온다. 찾은 순서로 되돌린다
    pages.sort_by_key(|p| p["index"].as_i64().unwrap_or(i64::MAX));
    Ok(pages
        .into_iter()
        // 동음이의 쪽은 자료가 아니라 갈림길이다
        .filter(|p| p["pageprops"]["disambiguation"].is_null())
        .filter_map(|p| {
            let text = p["extract"].as_str()?.trim();
            (!text.is_empty()).then_some(Entry {
                source: sources::WIKIPEDIA.into(),
                whole_line: false,
                url: p["canonicalurl"]
                    .as_str()
                    .or(p["fullurl"].as_str())?
                    .to_string(),
                title: format!("{} (위키백과)", p["title"].as_str()?),
                text: text.to_string(),
            })
        })
        .collect())
}

fn book_entries(v: &Value) -> Result<Vec<Entry>, String> {
    let docs = v["docs"].as_array().ok_or("답을 읽지 못했습니다")?;
    Ok(docs
        .iter()
        .filter_map(|d| {
            let key = d["key"].as_str().filter(|k| k.starts_with("/works/"))?;
            let title = one_line(d["title"].as_str()?);
            let authors: Vec<String> = d["author_name"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .take(3)
                .map(one_line)
                .collect();
            let mut line = title.clone();
            if !authors.is_empty() {
                line.push_str(&format!(" / {}", authors.join(", ")));
            }
            if let Some(y) = d["first_publish_year"].as_i64() {
                line.push_str(&format!(" / {y}"));
            }
            Some(Entry {
                source: sources::OPENLIBRARY.into(),
                whole_line: true,
                url: format!("{OPENLIBRARY}{key}"),
                title: format!("{title} (Open Library)"),
                text: line,
            })
        })
        .collect())
}

fn statistics_entry(v: &Value, indicator: &str) -> Result<Option<Entry>, String> {
    if !v[0]["message"].is_null() {
        return Err("그 나라나 지표의 통계가 없습니다".into());
    }
    let Some(rows) = v[1].as_array() else {
        return Ok(None);
    };
    let lines: Vec<String> = rows
        .iter()
        .filter_map(|r| {
            let value = r["value"].as_number()?;
            Some(format!(
                "{}, {}, {}: {}",
                one_line(r["country"]["value"].as_str()?),
                one_line(r["indicator"]["value"].as_str()?),
                r["date"].as_str()?,
                figure(value)
            ))
        })
        .collect();
    let Some(first) = rows.first().filter(|_| !lines.is_empty()) else {
        return Ok(None);
    };
    let text = |k: &str| one_line(first[k]["value"].as_str().unwrap_or(""));
    let mut url = Url::parse(&format!("https://data.worldbank.org/indicator/{indicator}"))
        .map_err(|e| e.to_string())?;
    url.query_pairs_mut()
        .append_pair("locations", first["country"]["id"].as_str().unwrap_or(""));
    Ok(Some(Entry {
        source: sources::WORLDBANK.into(),
        whole_line: true,
        url: url.into(),
        // 세계은행이 정한 출처 표시 꼴
        title: format!(
            "The World Bank: World Development Indicators: {} ({})",
            text("indicator"),
            text("country")
        ),
        text: lines.join("\n"),
    }))
}

/// 세계은행 API 주소면 (나라, 지표)
pub(crate) fn figures_at(url: &str) -> Option<(String, String)> {
    let url = Url::parse(url.trim()).ok()?;
    if url.host_str() != Url::parse(WORLDBANK).ok()?.host_str() {
        return None;
    }
    let mut p = url.path_segments()?;
    let mut word = |ok: fn(char) -> bool| -> Option<String> {
        let s = p.next()?;
        (!s.is_empty() && s.len() <= 40 && s.chars().all(ok)).then(|| s.to_string())
    };
    let plain = |c: char| c.is_ascii_alphanumeric();
    if word(plain)? != "v2" || word(plain)? != "country" {
        return None;
    }
    let country = word(plain)?;
    if word(plain)? != "indicator" {
        return None;
    }
    let indicator = word(|c| c.is_ascii_alphanumeric() || c == '.')?;
    Some((country, indicator))
}

/// 두뇌가 옮긴 해와 값이 맞는지 세계은행에 다시 묻는다. 하루 횟수와 켜고 끄기는 부르는 쪽이 본다
pub(crate) fn confirm_figures(
    country: &str,
    indicator: &str,
    quote: &str,
) -> Result<crate::Confirmed, String> {
    let at = Fetch::new(WORLDBANK, Duration::from_secs(1)).map_err(|e| e.to_string())?;
    let mut url = at.url(&format!("/v2/country/{country}/indicator/{indicator}"))?;
    url.query_pairs_mut()
        .extend_pairs([("format", "json"), ("mrnev", &YEARS.to_string())]);
    figures_in(&json(at.get(url)?)?, indicator, quote)
}

/// 구절에 해와 값이 함께 있는 줄만 받친다
fn figures_in(v: &Value, indicator: &str, quote: &str) -> Result<crate::Confirmed, String> {
    let entry = statistics_entry(v, indicator)?.ok_or("그 나라나 지표의 통계가 없습니다")?;
    let said = crate::scholar::numbers(quote);
    let has = |s: &str| said.iter().any(|n| n == s);
    let mut lines = Vec::new();
    let mut facts = entry.title.clone();
    for r in v[1].as_array().into_iter().flatten() {
        let (Some(date), Some(value)) = (r["date"].as_str(), r["value"].as_number()) else {
            continue;
        };
        let (raw, short) = (value.to_string(), figure(value));
        if !has(date) || !(has(&raw) || has(&short)) {
            continue;
        }
        lines.extend(
            entry
                .text
                .lines()
                .find(|l| l.contains(&format!(", {date}: ")))
                .map(str::to_string),
        );
        facts.push_str(&format!(" {raw}"));
    }
    if lines.is_empty() {
        return Err("그 해와 값이 통계에 없습니다".into());
    }
    Ok(crate::Confirmed {
        title: Some(entry.title),
        url: Some(entry.url),
        quote: Some(lines.join("\n")),
        facts,
    })
}

/// 정수는 그대로, 소수는 둘째 자리까지
fn figure(n: &serde_json::Number) -> String {
    match (n.as_i64(), n.as_f64()) {
        (Some(i), _) => i.to_string(),
        (_, Some(f)) => {
            let s = format!("{f:.2}");
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        }
        _ => n.to_string(),
    }
}

/// 두뇌에게 돌려줄 찾은 결과(JSON 글)
pub fn results_for_brain(entries: &[Entry]) -> String {
    let list: Vec<Value> = entries
        .iter()
        .map(|e| {
            serde_json::json!({
                "url": e.url,
                "title": e.title,
                "text": e.text.chars().take(TEXT_CHARS).collect::<String>(),
            })
        })
        .collect();
    serde_json::json!({ "results": list }).to_string()
}

/// 등록한 곳의 지금 목록 전부(계속 가져오기). 찾기 한 번으로 센다
pub fn latest(id: &str) -> Result<Vec<Entry>, String> {
    let r = References::new().map_err(|e| e.to_string())?;
    r.custom_with(id, Call::Search, |c, key| {
        custom::list(id, c, key, "", r.allow_local)
    })
}

/// 이 자료원에 한 번 물어 연결을 확인한다. 하루 찾기 횟수는 쓰지 않는다
pub fn probe(id: &str) -> Result<(), String> {
    let r = References::new().map_err(|e| e.to_string())?;
    r.probe(id)
}

impl References {
    fn probe(&self, id: &str) -> Result<(), String> {
        if let Some(c) = self.sources.custom(id) {
            // 찾는 말을 넣는 곳은 빈 결과도 멀쩡한 답이다
            let query = if c.url.contains("{q}") { "서울" } else { "" };
            let found = self.custom(id, query, Call::Lookup)?;
            return if found.is_empty() && query.is_empty() {
                Err("답은 왔지만 항목이 없습니다".into())
            } else {
                Ok(())
            };
        }
        let found = self.sources.call(id, Call::Lookup, || match id {
            sources::WIKIPEDIA => self.wikipedia(&self.wiki_ko, "서울"),
            sources::OPENLIBRARY => self.openlibrary("walden thoreau"),
            sources::WORLDBANK => self.worldbank("SP.POP.TOTL", "KOR"),
            _ => Err("모르는 자료 찾는 곳입니다".into()),
        })?;
        if found.is_empty() {
            return Err("답은 왔지만 있어야 할 자료가 없습니다".into());
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn figures_quoted_by_the_ai_are_checked_against_the_numbers() {
        let at = |u: &str| figures_at(u);
        assert_eq!(
            at(
                "https://api.worldbank.org/v2/country/KR/indicator/SP.DYN.TFRT.IN?format=json&mrnev=10"
            ),
            Some(("KR".into(), "SP.DYN.TFRT.IN".into()))
        );
        for no in [
            "https://data.worldbank.org/indicator/SP.DYN.TFRT.IN?locations=KR",
            "https://api.worldbank.org/v2/country/KR",
            "https://api.worldbank.org/v2/country/K%2FR/indicator/X",
            "https://evil.example/v2/country/KR/indicator/X",
        ] {
            assert_eq!(at(no), None, "{no}");
        }
        let row = |date: &str, value: f64| {
            serde_json::json!({ "indicator": { "value": "Fertility rate" },
                "country": { "id": "KR", "value": "Korea, Rep." }, "date": date, "value": value })
        };
        let v = serde_json::json!([{ "page": 1 }, [row("2024", 0.748), row("2023", 0.721)]]);
        let ask = |q: &str| figures_in(&v, "SP.DYN.TFRT.IN", q);
        for q in [
            "2024: 0.748",
            "\"date\":\"2024\",\"value\":0.748",
            "2024: 0.75",
        ] {
            let c = ask(q).unwrap();
            assert_eq!(
                c.quote.as_deref(),
                Some("Korea, Rep., Fertility rate, 2024: 0.75")
            );
            assert!(
                c.url
                    .unwrap()
                    .starts_with("https://data.worldbank.org/indicator/SP.DYN.TFRT.IN")
            );
            assert!(
                c.facts.contains("0.748"),
                "받은 그대로의 값도 요약의 숫자를 받친다"
            );
        }
        assert_eq!(
            ask("2024: 0.748, 2023: 0.721")
                .unwrap()
                .quote
                .unwrap()
                .lines()
                .count(),
            2
        );
        for wrong in ["2023: 0.748", "0.748", "2024", "2024: 0.9"] {
            assert!(ask(wrong).is_err(), "{wrong}");
        }
    }
    use crate::sources::SourceConfig;
    use crate::verify::tests::serve;
    use serde_json::json;

    fn at(base: &str) -> References {
        References::with([base; 4], Arc::default()).unwrap()
    }

    pub(crate) fn population() -> Entry {
        let row = |y: &str, n: Value| {
            json!({ "indicator": { "id": "SP.POP.TOTL", "value": "Population, total" },
                "country": { "id": "KR", "value": "Korea, Rep." }, "date": y, "value": n })
        };
        statistics_entry(
            &json!([{ "page": 1 }, [row("2023", json!(51712619)), row("2022", json!(51672569)), row("2021", Value::Null)]]),
            "SP.POP.TOTL",
        )
        .unwrap()
        .unwrap()
    }

    #[test]
    fn statistics_are_quoted_by_whole_lines() {
        let e = population();
        assert_eq!(
            e.url,
            "https://data.worldbank.org/indicator/SP.POP.TOTL?locations=KR"
        );
        assert_eq!(e.text.lines().count(), 2, "값이 없는 해는 뺀다");
        assert!(e.title.starts_with("The World Bank: "));
        e.quoted("Korea, Rep., Population, total, 2023: 51712619")
            .unwrap();
        for bad in [
            "51712619",
            "Population, total, 2023: 51712619",
            "Korea, Rep., Population, total, 2022: 51712619",
        ] {
            assert!(e.quoted(bad).is_err(), "{bad}");
        }
        assert!(statistics_entry(&json!([{ "message": [{ "id": "120" }] }]), "x").is_err());
        assert_eq!(
            statistics_entry(&json!([{ "total": 0 }, null]), "x"),
            Ok(None)
        );
        let n = |v: Value| figure(v.as_number().unwrap());
        assert_eq!(
            [
                n(json!(0.721)),
                n(json!(3.0)),
                n(json!(-5.13)),
                n(json!(33121.374))
            ],
            ["0.72", "3", "-5.13", "33121.37"]
        );
    }

    #[test]
    fn wikipedia_keeps_search_order_and_skips_forks() {
        let page = |i: i64, title: &str, text: &str| {
            json!({ "index": i, "title": title, "extract": text,
                "canonicalurl": format!("https://ko.wikipedia.org/wiki/{title}") })
        };
        let mut fork = page(1, "나무(동음)", "나무는 다음을 가리킨다");
        fork["pageprops"] = json!({ "disambiguation": "" });
        let v = json!({ "query": { "pages": [
            page(3, "숲", "숲은 나무가 우거진 곳이다."), fork, page(2, "가로수", "가로수는 길을 따라 심은 나무이다."), page(4, "빈쪽", "")
        ] } });
        let got = wikipedia_entries(&v).unwrap();
        let titles: Vec<&str> = got.iter().map(|e| e.title.as_str()).collect();
        assert_eq!(titles, ["가로수 (위키백과)", "숲 (위키백과)"]);
        got[0].quoted("길을 따라 심은 나무이다").unwrap();
        assert!(got[0].quoted("길을 따라 심은 꽃이다").is_err());
        assert!(wikipedia_entries(&json!({ "error": { "code": "x" } })).is_err());
        assert_eq!(
            wikipedia_entries(&json!({ "batchcomplete": true })),
            Ok(vec![])
        );
    }

    #[test]
    fn asks_each_source_through_the_registry() {
        let books = json!({ "docs": [
            { "key": "/works/OL1W", "title": "Walden", "author_name": ["Henry David Thoreau"], "first_publish_year": 1854 },
            { "key": "https://evil.example/", "title": "x" },
        ] });
        let base = serve(vec![(
            "/search.json?q=walden+pond&fields=key%2Ctitle%2Cauthor_name%2Cfirst_publish_year&limit=4",
            200,
            "application/json",
            books.to_string(),
        )]);
        let r = at(&base);
        // 주소와 이메일은 보내지 않는다
        let got = r
            .search("books", "walden me@example.org pond https://a.b")
            .unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].url, "https://openlibrary.org/works/OL1W");
        got[0]
            .quoted("Walden / Henry David Thoreau / 1854")
            .unwrap();
        assert_eq!(r.sources.today(sources::OPENLIBRARY).unwrap().searches, 1);

        // 이상한 지표와 나라는 보내기 전에 막는다
        assert!(r.statistics("../x", "KOR").is_err());
        assert!(r.statistics("SP.POP.TOTL", "K/R").is_err());
        assert_eq!(r.sources.today(sources::WORLDBANK).unwrap().searches, 0);

        // 끄면 두뇌에게 주는 곳에서도 빠진다
        let off = SourceConfig {
            on: false,
            per_day: 5,
            every_hours: 0,
        };
        r.sources.configure(
            [
                (sources::WIKIPEDIA.to_string(), off),
                (sources::WORLDBANK.to_string(), off),
            ]
            .into(),
        );
        let names: Vec<String> = r.places().into_iter().map(|p| p.name).collect();
        assert_eq!(names, ["books"]);
        assert!(!r.statistics_ready());
        assert!(
            r.search("wikipedia_ko", "나무")
                .unwrap_err()
                .contains("꺼 둔")
        );
    }

    /// 등록한 곳: 키는 키체인에서 꺼내 헤더에만 싣고, 답에 되돌아와도 지운다. 끄거나 지우면 부르지 않는다
    #[test]
    fn custom_sources_use_the_keychain_and_the_registry() {
        use crate::keys::{KeyStore, MemoryKeys, Secret};
        use std::io::{BufRead, BufReader, Write};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let heads = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = heads.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut r = BufReader::new(stream);
                let mut head = String::new();
                while r.read_line(&mut head).is_ok_and(|n| n > 2) {}
                let elsewhere = head.starts_with("GET /away");
                seen.lock().unwrap().push(head);
                let body = r#"{"items":[{"title":"그늘 조사","text":"키 SECRETKEY 로 받은 그늘 자료입니다"}]}"#;
                let (code, extra) = if elsewhere {
                    (302, "location: /elsewhere\r\n")
                } else {
                    (200, "")
                };
                let _ = write!(
                    r.get_mut(),
                    "HTTP/1.1 {code} X\r\n{extra}content-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        let c = |path: &str| custom::Custom {
            name: "내 자료".into(),
            kind: custom::Kind::Json,
            url: format!("{base}{path}"),
            header: Some("X-Api-Key".into()),
            map: custom::Map {
                list: "items".into(),
                title: "title".into(),
                link: String::new(),
                text: vec!["text".into()],
            },
        };
        let keys = Arc::new(MemoryKeys::default());
        let mut r = at(&base);
        r.allow_local = true;
        r.sources.set_keys(keys.clone());
        r.sources.set_customs_unchecked(
            [
                ("my-1".to_string(), c("/a")),
                ("my-2".to_string(), c("/away")),
            ]
            .into(),
        );
        assert!(r.places().iter().any(|p| p.name == "my-1"));

        assert!(r.search("my-1", "그늘").unwrap_err().contains("키가 없"));
        assert!(
            heads.lock().unwrap().is_empty(),
            "키가 없으면 부르지 않는다"
        );
        for id in ["my-1", "my-2"] {
            keys.set(&custom::key_account(id), &Secret::new("SECRETKEY"))
                .unwrap();
        }
        let got = r.search("my-1", "그늘").unwrap();
        assert!(!format!("{got:?}").contains("SECRETKEY"));
        let head = heads.lock().unwrap()[0].clone();
        assert!(
            head.to_lowercase().contains("x-api-key: secretkey"),
            "{head}"
        );

        // 키를 실은 요청은 넘겨주기를 따르지 않는다
        assert!(r.search("my-2", "그늘").unwrap_err().contains("넘겨주기"));
        assert_eq!(heads.lock().unwrap().len(), 2);

        let off = SourceConfig {
            on: false,
            per_day: 5,
            every_hours: 0,
        };
        r.sources.configure([("my-1".to_string(), off)].into());
        assert!(r.search("my-1", "그늘").unwrap_err().contains("꺼 둔"));
        // 같은 호스트의 다른 등록이 켜져 있어도, 끈 곳의 쪽은 출처 확인도 하지 않는다
        assert_eq!(
            r.sources.page_of(&format!("{base}/posts/1")).as_deref(),
            Some("my-1")
        );
        assert_eq!(r.sources.page_of("https://other.example/"), None);
        r.sources.set_customs(Default::default());
        assert!(r.search("my-2", "그늘").is_err());
        assert_eq!(heads.lock().unwrap().len(), 2);
    }

    /// 진짜 자료원에 묻는다: `cargo test -p yeobaek-brain real_ -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_wikipedia() {
        for (p, q) in [
            (Place::WikipediaKo, "가로수 도시"),
            (Place::WikipediaEn, "urban trees"),
        ] {
            let got = at_real().search(p.name(), q);
            println!("{p:?}: {got:#?}");
            assert!(!got.unwrap().is_empty());
        }
    }

    #[test]
    #[ignore]
    fn real_books_and_statistics() {
        let r = at_real();
        let got = r.search("books", "urban trees");
        println!("{got:#?}");
        assert!(!got.unwrap().is_empty());
        let mut empty = Vec::new();
        for (id, name) in INDICATORS {
            match r.statistics(id, "KOR") {
                Ok(e) if !e.is_empty() => {
                    println!(
                        "{id} {name}: {} | {}",
                        e[0].title,
                        e[0].text.lines().next().unwrap()
                    )
                }
                other => empty.push((id, other)),
            }
        }
        assert!(empty.is_empty(), "{empty:?}");
    }

    fn at_real() -> References {
        References::with([WIKI_KO, WIKI_EN, OPENLIBRARY, WORLDBANK], Arc::default()).unwrap()
    }
}
