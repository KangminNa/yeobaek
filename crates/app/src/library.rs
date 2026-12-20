//! 서재 검색을 글 쪽에 잇는다: 맥락 항목 "서재 N"과, 차면 보내기 때 모델 없이 만드는 카드.
//! 색인은 앱(lib.rs)이 잠그고 찾는다. 여기는 무엇을 찾을지 정하고, 찾은 것을 세션에 담는다.

use serde_json::{Value, json};
use yeobaek_core::card::{CardKind, CardStatus, Source};
use yeobaek_core::keyword;
use yeobaek_library::claude_code::Speaker;
use yeobaek_library::search::{Hit, HitKind};
use yeobaek_store::{CardRow, kind};

use crate::session::{Session, enum_name};

/// 맥락에 넣는 서재 조각 수
pub const CONTEXT_HITS: usize = 4;
/// 차면 보내기 한 번에 서재에서 만드는 카드 수
pub const CARD_HITS: usize = 3;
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

/// 원문에 그대로 있는 구절(말줄임표를 뗀 조각)
fn quote(h: &Hit) -> String {
    h.snippet.trim_matches('…').trim().to_string()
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

    pub fn take_library_due(&mut self) -> Option<LibraryAsk> {
        self.library_due.take()
    }

    /// 서재에서 찾은 것을 카드로 쌓는다(모델 없음). 이미 카드가 있는 곳은 건너뛴다. 더한 수
    pub fn add_library_cards(
        &mut self,
        ask: &LibraryAsk,
        hits: &[Hit],
        at_ms: u64,
    ) -> Result<usize, String> {
        let err = |e: yeobaek_store::Error| format!("기록하지 못했습니다: {e}");
        let mut known = self.store.card_locators().map_err(err)?;
        let mut reason = ask.reason.clone();
        if let Some(o) = reason.as_object_mut() {
            o.insert("via".into(), json!("library"));
        }
        let mut rows = Vec::new();
        for h in hits.iter().take(CARD_HITS) {
            let locator = h.key();
            if known.contains(&locator) {
                continue;
            }
            known.push(locator.clone());
            let id =
                blake3::hash(format!("{at_ms}:{locator}").as_bytes()).to_hex()[..16].to_string();
            let sources = vec![Source {
                title: h.title.clone(),
                locator,
                quote: Some(quote(h)),
            }];
            self.store
                .add_card(&CardRow {
                    id: id.clone(),
                    kind: enum_name(&CardKind::Related),
                    about: source_label(h),
                    summary: summary(&ask.terms),
                    sources: serde_json::to_string(&sources).unwrap_or_else(|_| "[]".into()),
                    keywords: serde_json::to_string(&ask.terms).unwrap_or_else(|_| "[]".into()),
                    anchor_text: ask.anchor.clone(),
                    status: enum_name(&CardStatus::New),
                    trigger_reason: reason.to_string(),
                    created_at: at_ms,
                })
                .map_err(err)?;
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
            Some("모델은 문맥 가운데를 놓친다")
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
