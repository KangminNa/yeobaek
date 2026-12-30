//! 자료원: 여백이 자료를 찾으러 가는 곳. 사용자가 하나씩 켜고 끄고, 하루에 찾는 횟수를 정한다.
//!
//! - 끈 자료원에는 아무것도 보내지 않는다. 찾기도, 출처 확인도 하지 않는다. 그래서 끈 색인의 논문은
//!   확인할 수 없고, 확인하지 못한 출처는 카드가 되지 않는다.
//! - 하루 횟수는 찾기에만 건다. 출처 확인까지 막으면 이미 찾은 자료가 까닭 모르게 버려진다. 확인도 세기는 한다.
//! - 장부에는 횟수와 마지막 결과(성공, 오류 종류)만 남긴다. 검색어는 남기지 않는다.
//! - 색인 객체([`crate::scholar::Indexes`])는 두뇌와 출처 확인이 따로 만든다. 그래서 설정과 장부는
//!   앱 전체가 하나([`shared`])를 함께 본다. 설정을 바꾸면 두뇌를 다시 잇지 않아도 바로 듣는다.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use serde::{Deserialize, Serialize};

use crate::custom::{self, Custom};
use crate::keys::{KeyStore, Secret};

pub const CROSSREF: &str = "crossref";
pub const ARXIV: &str = "arxiv";
pub const WIKIPEDIA: &str = "wikipedia";
pub const OPENLIBRARY: &str = "openlibrary";
pub const WORLDBANK: &str = "worldbank";

/// 여백에 들어 있는 자료원
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Info {
    pub id: &'static str,
    pub name: &'static str,
    /// 무엇이 있나
    pub about: &'static str,
    pub home: &'static str,
}

pub const BUILTIN: [Info; 5] = [
    Info {
        id: CROSSREF,
        name: "Crossref",
        about: "학술지·학회 논문(DOI). 철회된 논문인지도 여기서 확인합니다.",
        home: "https://www.crossref.org",
    },
    Info {
        id: ARXIV,
        name: "arXiv",
        about: "물리·수학·컴퓨터 과학 등의 논문 초고. 아직 심사 전인 글도 있습니다.",
        home: "https://arxiv.org",
    },
    Info {
        id: WIKIPEDIA,
        name: "위키백과",
        about: "백과사전(한국어, 영어). 뜻과 배경을 볼 때 좋습니다. 누구나 고칠 수 있으니 중요한 사실은 그 글이 댄 원래 출처도 보세요.",
        home: "https://ko.wikipedia.org",
    },
    Info {
        id: OPENLIBRARY,
        name: "Open Library",
        about: "책 목록(제목, 지은이, 처음 나온 해). 책의 본문은 찾지 않습니다. 한국어 책은 적습니다.",
        home: "https://openlibrary.org",
    },
    Info {
        id: WORLDBANK,
        name: "세계은행 통계",
        about: "나라별 인구, 출산율, 경제, 교육, 의료 등 자주 쓰는 지표 15가지의 최근 값.",
        home: "https://data.worldbank.org",
    },
];

pub fn info(id: &str) -> Option<&'static Info> {
    BUILTIN.iter().find(|s| s.id == id)
}

/// 이 주소가 어느 자료원의 쪽인가(백과, 책, 통계). 논문 주소는 [`crate::scholar::paper_id`]가 본다
pub fn of_page(url: &str) -> Option<&'static str> {
    let url = reqwest::Url::parse(url.trim()).ok()?;
    let host = url.host_str()?.trim_end_matches('.').to_ascii_lowercase();
    [
        ("wikipedia.org", WIKIPEDIA),
        ("openlibrary.org", OPENLIBRARY),
        ("worldbank.org", WORLDBANK),
        ("arxiv.org", ARXIV),
        ("crossref.org", CROSSREF),
    ]
    .into_iter()
    .find(|(d, _)| host == *d || host.strip_suffix(d).is_some_and(|h| h.ends_with('.')))
    .map(|(_, id)| id)
}

pub const PER_DAY: (u32, u32) = (1, 1000);
pub const MAX_EVERY_HOURS: u32 = 24 * 7;

/// 자료원 하나의 설정(`[sources.<id>]`)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SourceConfig {
    pub on: bool,
    /// 하루에 찾는 횟수
    pub per_day: u32,
    /// 새 글을 가져오는 주기(시간). 0이면 안 한다. 직접 등록한 곳 가운데 검색어가 필요 없는 곳만 쓴다
    pub every_hours: u32,
}

impl Default for SourceConfig {
    fn default() -> Self {
        Self {
            on: true,
            per_day: 200,
            every_hours: 0,
        }
    }
}

impl SourceConfig {
    pub fn checked(self) -> Self {
        Self {
            per_day: self.per_day.clamp(PER_DAY.0, PER_DAY.1),
            every_hours: self.every_hours.min(MAX_EVERY_HOURS),
            ..self
        }
    }
}

/// 설정에 적힌 자료원들. 적히지 않은 것은 기본값이다
pub type Sources = BTreeMap<String, SourceConfig>;

/// 직접 등록한 자료원들: id → 등록
pub type Customs = BTreeMap<String, Custom>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Call {
    Search,
    /// 출처 확인
    Lookup,
}

/// 오늘 부른 횟수와 마지막 결과
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Tally {
    pub searches: u32,
    pub lookups: u32,
    pub last: Option<Last>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Last {
    pub at_ms: u64,
    /// 실패했으면 오류 종류("시간 초과", "HTTP 500")
    pub error: Option<String>,
}

/// 횟수를 적는 곳. 앱은 파일에, 시험과 터미널은 메모리에 적는다. "오늘"은 적는 쪽이 정한다
pub trait Ledger: Send {
    fn today(&self, id: &str) -> Result<Tally, String>;
    fn record(&self, id: &str, call: Call, error: Option<&str>) -> Result<(), String>;
}

/// 메모리 장부. 날을 나누지 않는다(앱이 켜져 있는 동안의 합)
#[derive(Default)]
struct MemoryLedger(Mutex<HashMap<String, Tally>>);

impl Ledger for MemoryLedger {
    fn today(&self, id: &str) -> Result<Tally, String> {
        let m = self.0.lock().map_err(|e| e.to_string())?;
        Ok(m.get(id).cloned().unwrap_or_default())
    }

    fn record(&self, id: &str, call: Call, error: Option<&str>) -> Result<(), String> {
        let mut m = self.0.lock().map_err(|e| e.to_string())?;
        let t = m.entry(id.to_string()).or_default();
        match call {
            Call::Search => t.searches += 1,
            Call::Lookup => t.lookups += 1,
        }
        t.last = Some(Last {
            at_ms: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as u64),
            error: error.map(str::to_string),
        });
        Ok(())
    }
}

/// 자료원 설정과 장부
pub struct Registry {
    config: RwLock<Sources>,
    customs: RwLock<Customs>,
    /// 등록한 자료원의 키가 있는 곳. 앱이 켤 때 키체인을 건다
    keys: RwLock<Option<Arc<dyn KeyStore>>>,
    ledger: Mutex<Box<dyn Ledger>>,
}

impl Default for Registry {
    fn default() -> Self {
        Self {
            config: RwLock::default(),
            customs: RwLock::default(),
            keys: RwLock::default(),
            ledger: Mutex::new(Box::<MemoryLedger>::default()),
        }
    }
}

/// 앱 전체가 함께 보는 것
pub fn shared() -> Arc<Registry> {
    static SHARED: OnceLock<Arc<Registry>> = OnceLock::new();
    SHARED.get_or_init(Default::default).clone()
}

impl Registry {
    pub fn configure(&self, sources: Sources) {
        *self.config.write().unwrap_or_else(|e| e.into_inner()) = sources;
    }

    /// 직접 등록한 것들. 설정 파일을 손으로 고쳐 이상해진 것은 뺀다
    pub fn set_customs(&self, customs: Customs) {
        let ok = customs
            .into_iter()
            .filter(|(id, _)| info(id).is_none())
            .filter_map(|(id, c)| match c.checked() {
                Ok(c) => Some((id, c)),
                Err(e) => {
                    eprintln!("등록한 자료 찾는 곳 {id}를 쓰지 않습니다: {e}");
                    None
                }
            })
            .collect();
        *self.customs.write().unwrap_or_else(|e| e.into_inner()) = ok;
    }

    /// 시험용: https가 아닌 가짜 서버도 키와 함께 부를 수 있게 검사 없이 건다
    #[cfg(test)]
    pub fn set_customs_unchecked(&self, customs: Customs) {
        *self.customs.write().unwrap() = customs;
    }

    /// 이 주소가 어느 자료원의 쪽인가. 등록한 곳은 호스트가 같으면 그곳으로 보고, 끈 곳이 하나라도 있으면 그것을 돌려준다
    /// (끈 곳으로 출처 확인이 나가지 않게)
    pub fn page_of(&self, url: &str) -> Option<String> {
        if let Some(id) = of_page(url) {
            return Some(id.into());
        }
        let host = reqwest::Url::parse(url.trim())
            .ok()?
            .host_str()?
            .to_ascii_lowercase();
        let mut same: Vec<String> = self
            .customs()
            .into_iter()
            .filter(|(_, c)| c.host().as_deref() == Some(&host))
            .map(|(id, _)| id)
            .collect();
        same.sort_by_key(|id| self.config(id).on);
        same.into_iter().next()
    }

    pub fn customs(&self) -> Customs {
        self.customs
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn custom(&self, id: &str) -> Option<Custom> {
        self.customs
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .cloned()
    }

    /// 새 글을 계속 가져올 곳: (id, 주기). 켜져 있고 주기를 정한 곳만
    pub fn watched(&self) -> Vec<(String, u32)> {
        self.customs()
            .into_iter()
            .filter(|(_, c)| c.watchable())
            .filter_map(|(id, _)| {
                let c = self.config(&id);
                (c.on && c.every_hours > 0).then_some((id, c.every_hours))
            })
            .collect()
    }

    pub fn set_keys(&self, keys: Arc<dyn KeyStore>) {
        *self.keys.write().unwrap_or_else(|e| e.into_inner()) = Some(keys);
    }

    /// 등록한 자료원의 키
    pub fn key(&self, id: &str) -> Result<Option<Secret>, String> {
        let keys = self
            .keys
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .ok_or("키체인이 없습니다")?;
        keys.get(&custom::key_account(id))
            .map_err(|e| e.to_string())
    }

    pub fn keep_in(&self, ledger: Box<dyn Ledger>) {
        *self.ledger.lock().unwrap_or_else(|e| e.into_inner()) = ledger;
    }

    pub fn config(&self, id: &str) -> SourceConfig {
        self.config
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .copied()
            .unwrap_or_default()
            .checked()
    }

    pub fn today(&self, id: &str) -> Result<Tally, String> {
        self.ledger
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .today(id)
    }

    /// 지금 불러도 되나. 안 되면 까닭
    pub fn allow(&self, id: &str, call: Call) -> Result<(), String> {
        let c = self.config(id);
        if !c.on {
            return Err("꺼 둔 자료 찾는 곳입니다".into());
        }
        if call == Call::Search && self.today(id)?.searches >= c.per_day {
            return Err(format!("오늘 찾을 횟수({}번)를 다 썼습니다", c.per_day));
        }
        Ok(())
    }

    /// 되는지 보고, 부르고, 장부에 적는다. 장부에 적지 못해도 받은 답은 돌려준다
    pub fn call<T>(
        &self,
        id: &str,
        call: Call,
        f: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        self.allow(id, call)?;
        let result = f();
        self.record(id, call, result.as_ref().err().map(String::as_str));
        result
    }

    /// 장부에 적는다. 두뇌가 자기 웹 도구로 찾은 것([`crate::by_web`])은 부른 뒤에야 안다
    pub fn record(&self, id: &str, call: Call, error: Option<&str>) {
        let kept = self
            .ledger
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .record(id, call, error);
        if let Err(e) = kept {
            eprintln!("자료 찾는 곳 장부에 적지 못했습니다: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(id: &str, on: bool, per_day: u32) -> Registry {
        let r = Registry::default();
        r.configure(
            [(
                id.to_string(),
                SourceConfig {
                    on,
                    per_day,
                    every_hours: 0,
                },
            )]
            .into(),
        );
        r
    }

    #[test]
    fn off_means_nothing_is_sent() {
        let r = with(ARXIV, false, 10);
        for call in [Call::Search, Call::Lookup] {
            let e = r
                .call::<()>(ARXIV, call, || panic!("끈 자료 찾는 곳을 불렀다"))
                .unwrap_err();
            assert!(e.contains("꺼 둔"), "{e}");
        }
        assert_eq!(r.today(ARXIV).unwrap(), Tally::default());
        assert!(r.config(CROSSREF).on, "적히지 않은 것은 기본값(켜짐)");
    }

    #[test]
    fn pages_belong_to_their_source() {
        assert_eq!(
            of_page("https://ko.m.wikipedia.org/wiki/x"),
            Some(WIKIPEDIA)
        );
        assert_eq!(
            of_page("https://OpenLibrary.org/works/OL1W"),
            Some(OPENLIBRARY)
        );
        assert_eq!(of_page("https://notwikipedia.org/"), None);
        assert_eq!(of_page("https://wikipedia.org.evil.example/"), None);
    }

    /// 하루 횟수는 찾기만 막는다. 실패한 찾기도 센다
    #[test]
    fn daily_count_stops_searches_but_not_checks() {
        let r = with(CROSSREF, true, 2);
        r.call(CROSSREF, Call::Search, || Ok(())).unwrap();
        r.call::<()>(CROSSREF, Call::Search, || Err("HTTP 500".into()))
            .unwrap_err();
        let t = r.today(CROSSREF).unwrap();
        assert_eq!((t.searches, t.lookups), (2, 0));
        assert_eq!(t.last.unwrap().error.as_deref(), Some("HTTP 500"));
        let e = r
            .call::<()>(CROSSREF, Call::Search, || panic!("한도를 넘어 불렀다"))
            .unwrap_err();
        assert!(e.contains("2번"), "{e}");
        r.call(CROSSREF, Call::Lookup, || Ok(())).unwrap();
        let t = r.today(CROSSREF).unwrap();
        assert_eq!((t.searches, t.lookups), (2, 1));
        assert_eq!(t.last.unwrap().error, None);
    }
}
