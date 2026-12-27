//! 서재 검색을 글 쪽에 잇는다: 맥락 항목 "서재 N"과, 차면 보내기 때 모델 없이 만드는 카드.
//! 색인은 앱(commands/library.rs)이 잠그고 찾는다. 여기는 무엇을 찾을지 정하고, 찾은 것을 세션에 담는다.

use serde_json::{Value, json};
use yeobaek_core::card::{CardKind, Source};
use yeobaek_core::keyword;
use yeobaek_core::predict::HIT_WORDS;
use yeobaek_core::text::one_line;
use yeobaek_library::claude_code::Speaker;
use yeobaek_library::search::{Hit, HitKind};
use yeobaek_store::kind;

use crate::session::{NewCard, Session, err};

/// 맥락에 넣는 서재 조각 수
pub const CONTEXT_HITS: usize = 4;
/// 차면 보내기 한 번에 서재에서 만드는 카드 수
pub const CARD_HITS: usize = 3;
/// 카드감을 고르려고 찾는 조각 수. 낱말이 많이 든 긴 대화가 앞을 차지해서 넉넉히 받아 거른다
pub const CARD_SEARCH: usize = 40;
/// 맞은 낱말들이 이 글자 수 안에 모여 있어야 한다. 긴 대화에는 아무 낱말 둘이나 멀리 떨어져 들어 있다
const NEAR_CHARS: usize = 150;
/// 카드에 보일 구절: 처음 맞은 곳 앞 60자부터 220자
const QUOTE_BEFORE: usize = 60;
const QUOTE_CHARS: usize = 220;
/// 쓰는 곳 문단에서 뽑는 찾을 낱말 수
const QUERY_TERMS: usize = 6;

/// 차면 보내기 때 서재에서 찾을 것
#[derive(Debug, Clone)]
pub struct LibraryAsk {
    pub terms: Vec<String>,
    pub anchor: String,
    pub reason: Value,
}

/// "12월 3일"(사용자 시간대)
pub fn day_label(at_ms: u64) -> String {
    jiff::Timestamp::from_millisecond(at_ms as i64)
        .map(|t| {
            let d = t.to_zoned(jiff::tz::TimeZone::system()).date();
            format!("{}월 {}일", d.month(), d.day())
        })
        .unwrap_or_default()
}

/// 출처를 사람 말로: "논문.pdf 3쪽", "내 글 「서론」", "12월 3일 대화(논문)에서 당신이 한 말"
pub fn source_label(h: &Hit) -> String {
    match h.kind {
        HitKind::Material => match h.page {
            Some(p) => format!("{} {p}쪽", h.title),
            None => h.title.clone(),
        },
        HitKind::Writing => format!("내 글 「{}」", h.title),
        HitKind::Session => {
            let who = match h.speaker {
                Some(Speaker::User) => "당신이 한 말",
                Some(Speaker::Model) => "모델이 한 말",
                None => "말",
            };
            let day = h.at_ms.map(day_label).unwrap_or_default();
            format!("{day} 대화({})에서 {who}", h.title)
                .trim()
                .to_string()
        }
    }
}

/// 두뇌에 갈 글. 대화는 누가 한 말인지 섞지 않는다
pub fn context_body(hits: &[Hit]) -> String {
    hits.iter()
        .map(|h| format!("[{}] <{}>\n{}", source_label(h), h.key(), h.text.trim()))
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// 카드 요약. 조각은 인용(원문 그대로)으로 보이므로 여기서는 어떻게 찾았는지만 적는다
fn summary(terms: &[String]) -> String {
    let t: Vec<&str> = terms.iter().take(3).map(String::as_str).collect();
    if t.is_empty() {
        "서재에서 찾음".into()
    } else {
        format!("서재에서 찾음 · {}", t.join("·"))
    }
}

/// 찾는 낱말이 가장 많이 모인 자리
struct Passage {
    words: Vec<String>,
    quote: String,
}

/// 낱말 [`HIT_WORDS`]개(찾는 낱말이 하나뿐이면 하나)가 가까이 모여 있는 자리. 없으면 `None`.
/// 제목(파일 이름, 글 제목)에 찾는 낱말이 있으면 그것을 다룬 글이므로 하나로 된다
fn passage(title: &str, text: &str, terms: &[String]) -> Option<Passage> {
    let title = title.to_lowercase();
    let need = if terms.iter().any(|t| title.contains(t.as_str())) {
        1
    } else {
        HIT_WORDS.min(terms.len())
    };
    let flat = one_line(text);
    // 맞은 낱말의 (글자 자리, 몇째 낱말)
    let mut found: Vec<(usize, usize)> = Vec::new();
    let mut at = 0;
    for w in flat.split(|c: char| !c.is_alphanumeric()) {
        if let Some(t) = keyword::normalize(w).and_then(|k| terms.iter().position(|t| *t == k)) {
            found.push((at, t));
        }
        at += w.chars().count() + 1;
    }
    let mut best: (usize, Vec<usize>) = (0, Vec::new());
    for (i, &(from, _)) in found.iter().enumerate() {
        let mut here: Vec<usize> = found[i..]
            .iter()
            .take_while(|(p, _)| p - from <= NEAR_CHARS)
            .map(|&(_, t)| t)
            .collect();
        here.sort_unstable();
        here.dedup();
        if here.len() > best.1.len() {
            best = (from, here);
        }
    }
    let (from, words) = best;
    if words.is_empty() || words.len() < need {
        return None;
    }
    let quote: String = flat
        .chars()
        .skip(from.saturating_sub(QUOTE_BEFORE))
        .take(QUOTE_CHARS)
        .collect();
    Some(Passage {
        words: words.into_iter().map(|t| terms[t].clone()).collect(),
        quote: quote.trim().to_string(),
    })
}

/// 가져온 지난 대화에서 온 카드인가. 저절로 부르는 일에는 보내지 않는다
pub fn from_talk(sources: &[Source]) -> bool {
    sources.iter().any(|s| s.locator.starts_with("서재:세션/"))
}

impl Session {
    /// 쓰는 곳 문단의 키워드(없으면 지금 초점)로 서재에서 찾을 말
    pub fn library_query(&self, cursor: Option<usize>) -> String {
        let (near, _) = crate::talk::near_cursor(self.tracker.doc(), cursor);
        let mut terms = keyword::top(&near.join("\n"), QUERY_TERMS);
        if terms.is_empty() {
            terms = keyword::top(self.tracker.doc(), QUERY_TERMS);
        }
        terms.join(" ")
    }

    pub fn set_library(&mut self, hits: Vec<Hit>) {
        self.library = hits;
    }

    /// 가져온 대화를 지웠다: 찾아 둔 구절에서도 뺀다
    pub fn forget_sessions(&mut self) {
        self.library.retain(|h| h.kind != HitKind::Session);
    }

    /// 저절로 부르는 일에 보낼 서재 조각. 가져온 지난 대화는 뺀다: 다른 일로 한 말이 묻지 않고 나가지 않게
    pub(crate) fn library_unasked(&self) -> Vec<Hit> {
        let mine = self.library.iter().filter(|h| h.kind != HitKind::Session);
        mine.take(CONTEXT_HITS).cloned().collect()
    }

    pub fn take_library_due(&mut self) -> Option<LibraryAsk> {
        self.library_due.take()
    }

    /// 서재에서 찾은 것 가운데 낱말이 모여 있는 것만 카드로 쌓는다(모델 없음). 많이 모인 것부터. 이미 카드가 있는 곳은 건너뛴다. 더한 수
    pub fn add_library_cards(
        &mut self,
        ask: &LibraryAsk,
        hits: &[Hit],
        at_ms: u64,
    ) -> Result<usize, String> {
        let mut known = self.store.card_locators().map_err(err)?;
        let mut reason = ask.reason.clone();
        if let Some(o) = reason.as_object_mut() {
            o.insert("via".into(), json!("library"));
        }
        let mut rows = Vec::new();
        let mut near: Vec<(&Hit, Passage)> = hits
            .iter()
            .filter_map(|h| {
                // 대화의 제목은 프로젝트 이름이라 무엇을 말했는지 알려주지 않는다
                let title = if h.kind == HitKind::Session {
                    ""
                } else {
                    &h.title
                };
                Some((h, passage(title, &h.text, &ask.terms)?))
            })
            .collect();
        near.sort_by_key(|(_, p)| std::cmp::Reverse(p.words.len()));
        for (h, p) in near.into_iter().take(CARD_HITS) {
            let locator = h.key();
            if known.contains(&locator) {
                continue;
            }
            known.push(locator.clone());
            let seed = format!("{at_ms}:{locator}");
            let sources = vec![Source {
                title: h.title.clone(),
                locator,
                quote: Some(p.quote),
            }];
            let id = self.add_card(
                NewCard {
                    seed,
                    kind: CardKind::Related,
                    about: source_label(h),
                    summary: summary(&p.words),
                    sources: &sources,
                    keywords: &ask.terms,
                    anchor: &ask.anchor,
                    reason: &reason,
                },
                at_ms,
            )?;
            rows.push((
                at_ms,
                kind::CARD_ADDED,
                json!({ "id": id, "via": "library" }).to_string(),
            ));
        }
        let added = rows.len();
        self.store.append_events(rows).map_err(err)?;
        Ok(added)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::Clock;

    fn temp_doc(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("yeobaek-lib-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("본문.txt");
        std::fs::write(
            &path,
            "첫 문단은 서론이다.\n\n긴 문맥에서 모델은 가운데 정보를 놓친다. 문맥 길이가 길수록 더 그렇다.",
        )
        .unwrap();
        path
    }

    fn hit(kind: HitKind, title: &str, locator: &str, speaker: Option<Speaker>) -> Hit {
        Hit {
            kind,
            title: title.into(),
            locator: locator.into(),
            page: (kind == HitKind::Material).then_some(3),
            at_ms: (kind == HitKind::Session).then_some(1_797_555_600_000),
            speaker,
            text: "모델은 문맥 가운데를 놓친다는 관찰".into(),
            snippet: "…모델은 문맥 가운데를 놓친다…".into(),
            score: 20,
        }
    }

    #[test]
    fn labels_say_where_and_who() {
        let m = hit(HitKind::Material, "논문.pdf", "자료/논문.pdf", None);
        assert_eq!(source_label(&m), "논문.pdf 3쪽");
        let w = hit(HitKind::Writing, "서론", "글/서론/본문.txt", None);
        assert_eq!(source_label(&w), "내 글 「서론」");
        let u = hit(
            HitKind::Session,
            "논문",
            "세션/x.jsonl#1",
            Some(Speaker::User),
        );
        let m2 = hit(
            HitKind::Session,
            "논문",
            "세션/x.jsonl#2",
            Some(Speaker::Model),
        );
        assert!(
            source_label(&u).ends_with("대화(논문)에서 당신이 한 말"),
            "{}",
            source_label(&u)
        );
        assert!(source_label(&m2).ends_with("모델이 한 말"));
        assert!(source_label(&u).contains("월 "));
        let body = context_body(&[m, u]);
        assert!(body.contains("<서재:자료/논문.pdf#p3>"));
        assert!(body.contains("당신이 한 말"));
    }

    #[test]
    fn query_comes_from_the_paragraph_being_written() {
        let (s, _) = Session::open(&temp_doc("query")).unwrap();
        let end = s.tracker.doc().encode_utf16().count();
        let q = s.library_query(Some(end));
        assert!(q.contains("문맥") && q.contains("모델"), "{q}");
    }

    #[test]
    fn cards_need_two_words_close_together() {
        let terms = |ws: &[&str]| ws.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        let passage = |text: &str, terms: &[String]| super::passage("", text, terms);
        let two = terms(&["그늘", "보도", "가로수"]);
        let far = format!("그늘 이야기. {} 보도 이야기.", "다른 말 ".repeat(100));
        assert!(passage("그늘만 나온다.", &two).is_none(), "하나뿐");
        assert!(passage("그늘 그늘 그늘", &two).is_none(), "같은 낱말");
        assert!(passage(&far, &two).is_none(), "멀리 떨어짐");
        // 먼저 나온 하나가 아니라 모인 자리를 옮긴다
        let p = passage(&format!("{far}\n\n가로수 그늘은 보도를 식힌다."), &two).unwrap();
        assert_eq!(p.words, two);
        assert!(
            p.quote.ends_with("가로수 그늘은 보도를 식힌다."),
            "{}",
            p.quote
        );
        assert!(p.quote.chars().count() <= QUOTE_CHARS);
        // 찾는 낱말이 하나뿐이면 하나로 된다. 없으면 아무것도 아니다
        assert!(passage("그늘만 나온다.", &two[..1]).is_some());
        assert!(passage("그늘", &[]).is_none());
        // 제목이 그 낱말이면 하나로 된다. 본문에도 있어야 한다
        assert!(super::passage("그늘 연구.pdf", "그늘만 나온다.", &two).is_some());
        assert!(super::passage("그늘 연구.pdf", "나무 이야기.", &two).is_none());
    }

    #[test]
    fn the_best_gathered_hits_become_cards() {
        let (mut s, _) = Session::open(&temp_doc("gathered")).unwrap();
        let ask = LibraryAsk {
            terms: ["문맥", "모델", "가운데"].map(String::from).into(),
            anchor: String::new(),
            reason: json!({}),
        };
        let mut hits: Vec<Hit> = (0..5)
            .map(|i| {
                let at = format!("세션/x.jsonl#{i}");
                let mut h = hit(HitKind::Session, "모델", &at, Some(Speaker::User));
                h.text = "모델 설정을 고친다.".into();
                h
            })
            .collect();
        let mut weak = hit(HitKind::Material, "둘.pdf", "자료/둘.pdf", None);
        weak.text = "모델과 문맥".into();
        hits.push(weak);
        hits.push(hit(HitKind::Material, "셋.pdf", "자료/셋.pdf", None));
        assert_eq!(s.add_library_cards(&ask, &hits, 1_000).unwrap(), 2);
        let cards = s.cards().unwrap();
        let mut said: Vec<&str> = cards.iter().map(|c| c.summary.as_str()).collect();
        said.sort_unstable();
        assert_eq!(
            said,
            [
                "서재에서 찾음 · 문맥·모델",
                "서재에서 찾음 · 문맥·모델·가운데"
            ]
        );
    }

    #[test]
    fn library_cards_are_made_once_and_show_in_context() {
        let (mut s, _) = Session::open(&temp_doc("cards")).unwrap();
        let ask = LibraryAsk {
            terms: vec!["문맥".into()],
            anchor: "긴 문맥에서".into(),
            reason: json!({ "send": false, "held": "over_budget" }),
        };
        let hits = vec![
            hit(HitKind::Material, "논문.pdf", "자료/논문.pdf", None),
            hit(
                HitKind::Session,
                "논문",
                "세션/x.jsonl#1",
                Some(Speaker::User),
            ),
        ];
        assert_eq!(s.add_library_cards(&ask, &hits, 1_000).unwrap(), 2);
        assert_eq!(
            s.add_library_cards(&ask, &hits, 2_000).unwrap(),
            0,
            "같은 곳은 한 번만"
        );
        let cards = s.cards().unwrap();
        assert_eq!(cards.len(), 2);
        assert!(
            cards
                .iter()
                .all(|c| c.trigger_reason.contains("\"via\":\"library\""))
        );
        assert_eq!(
            cards[0].sources[0].quote.as_deref(),
            Some("모델은 문맥 가운데를 놓친다는 관찰")
        );

        assert_eq!(cards[0].summary, "서재에서 찾음 · 문맥");

        // 카드가 된 곳은 "모은 자료"로 가므로 서재 항목에서 뺀다
        let mut more = hits.clone();
        more.push(hit(HitKind::Writing, "서론", "글/서론/본문.txt", None));
        s.set_library(more);
        let clock = Clock {
            now_ms: 3_000,
            day_start_ms: 0,
        };
        let ctx = s.context(None, clock).unwrap();
        let (item, part) = ctx.iter().find(|(i, _)| i.key == "library").unwrap();
        assert_eq!(item.label, "서재 1");
        assert!(!item.fixed, "뺄 수 있어야 한다");
        let body = &part.as_ref().unwrap().body;
        assert!(
            body.contains("글/서론/본문.txt") && !body.contains("자료/논문.pdf"),
            "{body}"
        );
    }
}
