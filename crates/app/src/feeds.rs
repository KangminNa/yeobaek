//! 계속 가져오기: 주기를 정한 자료원에서 새 글을 모아 두고, 지금 쓰는 내용과 맞을 때만 카드로 만든다. 모델은 쓰지 않는다.
//!
//! - 직접 등록한 곳 가운데 검색어가 필요 없는 곳만. 켜져 있고 주기를 정했을 때만 묻는다. 앱이 켜져 있는 동안만 돈다.
//! - 처음 가져온 글은 기준이다. 그 뒤에 처음 보인 글만 새 글이다.
//! - 가져오기도 자료원 문([`Registry::call`])을 지난다: 끄면 가지 않고, 하루 횟수에 든다.
//! - 새 글은 `sources.db`에 있고, 낱말이 [`HIT_WORDS`]개 이상 맞아야 카드가 된다. 피드에서 사라지고 30일이 지나면 지운다.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Mutex;

use serde_json::json;
use yeobaek_brain::reference::Entry;
use yeobaek_brain::seen_key;
use yeobaek_brain::sources::Registry;
use yeobaek_core::card::{CardKind, CardStatus, Source};
use yeobaek_core::claim::sentence_spans;
use yeobaek_core::keyword;
use yeobaek_core::predict::HIT_WORDS;
use yeobaek_store::{CardRow, FeedItem, Store, kind};

use crate::library::LibraryAsk;
use crate::session::{Clock, Session, enum_name};

const HOUR_MS: u64 = 3_600_000;
/// 한 번에 만드는 카드 수
const CARDS: usize = 2;
const QUOTE_CHARS: usize = 300;

pub struct Feeds {
    store: Option<Mutex<Store>>,
    /// 가져오기는 한 번에 하나만 돈다
    polling: Mutex<()>,
}

/// 지금 쓰는 내용과 맞은 새 글
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    /// 자료원 이름
    pub from: String,
    pub item: FeedItem,
    pub words: Vec<String>,
}

/// 물을 때가 되었나. 실패했으면 한 시간 뒤에 다시 묻는다. 시계가 뒤로 갔으면(마지막이 앞날) 묻는다
fn due(last: Option<(u64, bool)>, every_hours: u32, now_ms: u64) -> bool {
    let Some((at, ok)) = last else { return true };
    let every = if ok { every_hours.max(1) } else { 1 };
    at > now_ms || now_ms - at >= u64::from(every) * HOUR_MS
}

/// 같은 글인지 가르는 열쇠. 주소를 주지 않는 API는 여러 항목이 한 주소라 글까지 본다
fn item_of(e: Entry) -> FeedItem {
    let seed = if e.whole_line { &e.text } else { &e.title };
    let key = blake3::hash(format!("{}\n{seed}", e.url).as_bytes()).to_hex()[..32].to_string();
    FeedItem {
        key,
        title: e.title,
        url: e.url,
        text: e.text,
        whole_line: e.whole_line,
    }
}

impl Feeds {
    /// 장부를 열지 못하면 가져오지 않는다(무엇이 새 글인지 알 수 없다)
    pub fn open(db: Option<&Path>) -> Self {
        let store = db.and_then(|p| {
            if let Some(dir) = p.parent() {
                std::fs::create_dir_all(dir).ok()?;
            }
            Store::open(p)
                .inspect_err(|e| eprintln!("새 글 장부를 열지 못했습니다: {e}"))
                .ok()
        });
        Self {
            store: store.map(Mutex::new),
            polling: Mutex::new(()),
        }
    }

    fn with<T>(&self, f: impl FnOnce(&Store) -> yeobaek_store::Result<T>) -> Result<T, String> {
        let s = self.store.as_ref().ok_or("새 글 장부가 없습니다")?;
        f(&*s.lock().map_err(|e| e.to_string())?).map_err(|e| e.to_string())
    }

    /// 때가 된 곳에 묻는다. 새로 모인 글 수. 이미 도는 중이면 0
    pub fn poll(
        &self,
        registry: &Registry,
        fetch: &dyn Fn(&str) -> Result<Vec<Entry>, String>,
        now: fn() -> u64,
    ) -> usize {
        let Ok(_one) = self.polling.try_lock() else {
            return 0;
        };
        let mut fresh = 0;
        for (id, every) in registry.watched() {
            let Ok(last) = self.with(|s| s.feed_last(&id)) else {
                return fresh;
            };
            if !due(last, every, now()) {
                continue;
            }
            // 까닭은 자료원 화면의 "마지막 결과"에 남는다
            let got = fetch(&id);
            // 묻는 사이에 지우거나 껐으면 남기지 않는다
            if !registry.watched().iter().any(|(i, _)| *i == id) {
                continue;
            }
            let r = match got {
                Ok(entries) => {
                    let items: Vec<FeedItem> = entries.into_iter().map(item_of).collect();
                    self.with(|s| s.put_feed(&id, now(), &items))
                }
                Err(_) => self.with(|s| s.feed_failed(&id, now())).map(|()| 0),
            };
            match r {
                Ok(n) => fresh += n,
                Err(e) => eprintln!("새 글을 적지 못했습니다: {e}"),
            }
        }
        fresh
    }

    /// 모아 둔 새 글 가운데 낱말이 맞는 것. 많이 맞은 것부터, 같으면 새것부터. 끈 곳의 글은 쓰지 않는다
    pub fn matching(&self, registry: &Registry, terms: &[String]) -> Vec<Found> {
        let mut out = Vec::new();
        if terms.len() < HIT_WORDS {
            return out;
        }
        for (id, _) in registry.watched() {
            let from = registry.custom(&id).map(|c| c.name).unwrap_or_default();
            for item in self.with(|s| s.fresh_items(&id)).unwrap_or_default() {
                let here: HashSet<String> = keyword::keywords(&item.text).into_iter().collect();
                let words: Vec<String> = terms
                    .iter()
                    .filter(|t| here.contains(*t))
                    .cloned()
                    .collect();
                if words.len() >= HIT_WORDS {
                    out.push(Found {
                        from: from.clone(),
                        item,
                        words,
                    });
                }
            }
        }
        out.sort_by_key(|f| std::cmp::Reverse(f.words.len()));
        out
    }

    /// 들고 있는 새 글 수
    pub fn waiting(&self, id: &str) -> usize {
        self.with(|s| s.fresh_items(id)).map_or(0, |v| v.len())
    }

    /// 지웠거나 "안 함"으로 바꾼 곳의 글을 지운다. 다시 켜면 그때부터 새 글을 센다
    pub fn forget(&self, id: &str) -> Result<(), String> {
        if self.store.is_none() {
            return Ok(());
        }
        self.with(|s| s.drop_feed(id))
    }
}

/// 카드에 옮길 구절: 맞은 낱말이 가장 많이 든 문장. 값을 담은 줄은 전체. 늘 글에 그대로 있는 구절이다
fn quote(f: &Found) -> String {
    let text = &f.item.text;
    if f.item.whole_line {
        return text.clone();
    }
    // 첫 줄은 제목이다. 같은 수가 맞으면 본문 문장을 고른다
    let mut spans = sentence_spans(text);
    let head = text.find('\n').unwrap_or(text.len());
    spans.sort_by_key(|(a, _)| *a < head);
    let mut best = ("", 0);
    for (a, b) in spans {
        let s = &text[a..b];
        let here: HashSet<String> = keyword::keywords(s).into_iter().collect();
        let n = f.words.iter().filter(|w| here.contains(*w)).count();
        if n > best.1 {
            best = (s, n);
        }
    }
    best.0.chars().take(QUOTE_CHARS).collect()
}

impl Session {
    /// 새 글이 막 들어왔을 때 견줄 것: 지금 초점 낱말
    pub fn feed_ask(&self, clock: Clock) -> Result<LibraryAsk, String> {
        let now = self.now(clock)?;
        Ok(LibraryAsk {
            anchor: self.anchor(&now),
            terms: now.focus,
            reason: json!({ "send": false }),
        })
    }

    /// 맞은 새 글을 카드로 쌓는다(모델 없음). 이미 카드가 있는 글은 건너뛴다. 더한 수
    pub fn add_feed_cards(
        &mut self,
        ask: &LibraryAsk,
        found: &[Found],
        at_ms: u64,
    ) -> Result<usize, String> {
        if found.is_empty() {
            return Ok(0);
        }
        let err = |e: yeobaek_store::Error| format!("기록하지 못했습니다: {e}");
        let same = |url: &str, quote: &str, whole: bool| {
            // 값을 담은 줄은 여러 항목이 한 주소를 쓴다
            let tail = if whole { quote } else { "" };
            format!("{}\n{tail}", seen_key(url))
        };
        let mut known: HashSet<String> = HashSet::new();
        for s in self.all_cards()?.iter().flat_map(|c| &c.sources) {
            let q = s.quote.as_deref().unwrap_or("");
            known.insert(same(&s.locator, q, false));
            known.insert(same(&s.locator, q, true));
        }
        let mut reason = ask.reason.clone();
        if let Some(o) = reason.as_object_mut() {
            o.insert("via".into(), json!("feed"));
        }
        let mut rows = Vec::new();
        for f in found {
            if rows.len() == CARDS {
                break;
            }
            let quote = quote(f);
            let key = same(&f.item.url, &quote, f.item.whole_line);
            if quote.is_empty() || !known.insert(key) {
                continue;
            }
            let id = blake3::hash(format!("{at_ms}:{}", f.item.key).as_bytes()).to_hex()[..16]
                .to_string();
            let tail = format!(" ({})", f.from);
            let title = f.item.title.strip_suffix(&tail).unwrap_or(&f.item.title);
            let sources = vec![Source {
                title: f.item.title.clone(),
                locator: f.item.url.clone(),
                quote: Some(quote),
            }];
            self.store
                .add_card(&CardRow {
                    id: id.clone(),
                    kind: enum_name(&CardKind::Related),
                    about: title.to_string(),
                    summary: format!("{}의 새 글 · {}", f.from, f.words.join("·")),
                    sources: serde_json::to_string(&sources).unwrap_or_else(|_| "[]".into()),
                    keywords: serde_json::to_string(&f.words).unwrap_or_else(|_| "[]".into()),
                    anchor_text: ask.anchor.clone(),
                    status: enum_name(&CardStatus::New),
                    trigger_reason: reason.to_string(),
                    created_at: at_ms,
                })
                .map_err(err)?;
            rows.push((
                at_ms,
                kind::CARD_ADDED,
                json!({ "id": id, "via": "feed" }).to_string(),
            ));
        }
        let added = rows.len();
        self.store.append_events(rows).map_err(err)?;
        Ok(added)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::session::tests::temp_dir;
    use yeobaek_brain::custom::{Custom, Kind, Map};
    use yeobaek_brain::sources::{Call, SourceConfig};

    fn entry(n: u32, title: &str, body: &str) -> Entry {
        Entry {
            source: "my-1".into(),
            url: format!("https://blog.example/{n}"),
            title: format!("{title} (나무 소식)"),
            text: format!("{title}\n{body}"),
            whole_line: false,
        }
    }

    fn set(r: &Registry, on: bool, every_hours: u32) {
        let c = SourceConfig {
            on,
            every_hours,
            ..SourceConfig::default()
        };
        r.configure([("my-1".to_string(), c)].into());
    }

    fn registry(url: &str) -> Registry {
        let r = Registry::default();
        let c = Custom {
            name: "나무 소식".into(),
            kind: Kind::Feed,
            url: url.into(),
            header: None,
            map: Map::default(),
        };
        r.set_customs([("my-1".to_string(), c)].into());
        r
    }

    #[test]
    fn waits_for_its_turn_and_retries_failures_sooner() {
        let h = HOUR_MS;
        assert!(due(None, 24, 0));
        assert!(!due(Some((10 * h, true)), 6, 15 * h));
        assert!(due(Some((10 * h, true)), 6, 16 * h));
        assert!(due(Some((10 * h, false)), 24, 11 * h));
        assert!(due(Some((10 * h, true)), 6, 9 * h), "시계가 뒤로 갔다");
    }

    #[test]
    fn only_new_posts_that_fit_the_writing_become_cards() {
        let dir = temp_dir("feeds");
        let feeds = Feeds::open(Some(&dir.join("data/sources.db")));
        let r = registry("https://blog.example/rss");
        let posts = RefCell::new(vec![entry(1, "가로수 그늘", "그늘은 보도 온도를 낮춘다.")]);
        let asked = RefCell::new(0);
        let fetch = |id: &str| {
            r.call(id, Call::Search, || {
                *asked.borrow_mut() += 1;
                Ok(posts.borrow().clone())
            })
        };
        let words = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
        let terms = words("보도 그늘 온도");

        // 정하지 않았으면 묻지 않는다
        assert_eq!(feeds.poll(&r, &fetch, || 0), 0);
        assert_eq!(*asked.borrow(), 0);

        // 처음 것은 기준이다
        set(&r, true, 6);
        assert_eq!(feeds.poll(&r, &fetch, || 0), 0);
        assert!(feeds.matching(&r, &terms).is_empty());
        posts.borrow_mut().extend([
            entry(
                2,
                "여름 보도",
                "축제가 열린다. 나무 그늘이 보도의 온도를 낮춘다. 끝.",
            ),
            entry(3, "요리", "국을 끓인다."),
        ]);
        assert_eq!(feeds.poll(&r, &fetch, || HOUR_MS), 0, "아직 때가 아니다");
        assert_eq!(*asked.borrow(), 1);
        assert_eq!(feeds.poll(&r, &fetch, || 6 * HOUR_MS), 2);
        assert_eq!(
            feeds.poll(&r, &fetch, || 12 * HOUR_MS),
            0,
            "본 글은 새 글이 아니다"
        );
        assert_eq!(feeds.waiting("my-1"), 2);

        // 낱말 하나로는 모자란다
        assert!(feeds.matching(&r, &words("보도")).is_empty());
        assert!(feeds.matching(&r, &words("보도 바다")).is_empty());
        let found = feeds.matching(&r, &terms);
        assert_eq!(found.len(), 1);

        let path = dir.join("본문.txt");
        std::fs::write(&path, "나무 그늘이 보도의 온도를 낮춘다는 글을 쓴다.").unwrap();
        let (mut s, _) = Session::open(&path).unwrap();
        let ask = s
            .feed_ask(Clock {
                now_ms: 1,
                day_start_ms: 0,
            })
            .unwrap();
        assert!(
            !feeds.matching(&r, &ask.terms).is_empty(),
            "{:?}",
            ask.terms
        );
        assert_eq!(s.add_feed_cards(&ask, &found, 1_000).unwrap(), 1);
        assert_eq!(s.add_feed_cards(&ask, &found, 2_000).unwrap(), 0, "한 번만");
        let c = &s.cards().unwrap()[0];
        assert_eq!(c.about, "여름 보도");
        assert_eq!(c.summary, "나무 소식의 새 글 · 보도·그늘·온도");
        let q = c.sources[0].quote.as_deref().unwrap();
        assert_eq!(q, "나무 그늘이 보도의 온도를 낮춘다.");
        assert!(found[0].item.text.contains(q));

        // 끄면 묻지도, 모아 둔 글을 쓰지도 않는다
        set(&r, false, 6);
        assert_eq!(feeds.poll(&r, &fetch, || 99 * HOUR_MS), 0);
        assert_eq!(*asked.borrow(), 3);
        assert!(feeds.matching(&r, &terms).is_empty());

        // 잊으면 다시 처음부터: 있던 글은 기준이 된다
        set(&r, true, 6);
        feeds.forget("my-1").unwrap();
        assert_eq!(feeds.waiting("my-1"), 0);
        assert_eq!(feeds.poll(&r, &fetch, || 99 * HOUR_MS), 0);
    }

    #[test]
    fn places_that_need_a_query_are_not_watched() {
        let r = registry("https://api.example/s?q={q}");
        set(&r, true, 6);
        assert!(r.watched().is_empty());
    }

    /// 주소를 주지 않는 API의 값들은 한 주소라도 저마다 카드가 된다
    #[test]
    fn rows_that_share_an_address_are_told_apart() {
        let dir = temp_dir("feed-rows");
        let path = dir.join("본문.txt");
        std::fs::write(&path, "글").unwrap();
        let (mut s, _) = Session::open(&path).unwrap();
        let row = |text: &str| Found {
            from: "통계".into(),
            item: item_of(Entry {
                source: "my-1".into(),
                url: "https://stat.example/".into(),
                title: "인구 (통계)".into(),
                text: text.into(),
                whole_line: true,
            }),
            words: vec!["인구".into()],
        };
        let found = [row("서울, 인구, 9331828"), row("부산, 인구, 3266598")];
        assert_ne!(found[0].item.key, found[1].item.key);
        let ask = LibraryAsk {
            terms: vec![],
            anchor: String::new(),
            reason: json!({}),
        };
        assert_eq!(s.add_feed_cards(&ask, &found, 1).unwrap(), 2);
        assert_eq!(s.add_feed_cards(&ask, &found, 2).unwrap(), 0);
        assert_eq!(
            s.cards().unwrap()[1].sources[0].quote.as_deref(),
            Some("서울, 인구, 9331828")
        );
    }
}
