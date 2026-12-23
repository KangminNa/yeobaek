//! 쓸거리 추천: 패널 "다음에 쓸 것". 무엇을 쓸지와 근거만 보여준다. 본문에 넣는 길은 없다.
//!
//! - 두 길로 돈다. 사용자가 누르면 대화 두뇌로 바로. "멈추면 저절로"가 켜져 있으면 입력이 멈췄을 때 자동 수집 두뇌와
//!   그 하루 한도로([`Session::take_suggest`]: 10분에 한 번까지, 그사이 글이나 모은 자료가 늘었을 때만).
//! - 재료는 앱이 고르고 번호를 붙인다. 사용자가 머무는 문단은 망설인 흔적으로 앱이 고르고, 두뇌에는 "지금 머무는 곳"이라고만
//!   알린다. 지운 글과 타이밍은 가지 않는다.
//! - 요청은 `suggest`, 답은 `suggested`, 치운 것은 `suggest_off` 이벤트에 남는다. 화면은 마지막으로 성공한 답을 보여준다.
//! - 문단 근거의 자리는 볼 때마다 지금 본문에서 다시 찾는다.

use std::collections::HashSet;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::json;
use yeobaek_brain::BrainError;
use yeobaek_brain::proxy::Routed;
use yeobaek_brain::reading::find_quote;
use yeobaek_brain::suggest::{Material, MaterialKind, SuggestRequest, Suggestion, Suggestions};
use yeobaek_core::card::CardStatus;
use yeobaek_core::now::purpose_fit;
use yeobaek_core::text::{char_len, paragraphs};
use yeobaek_store::{UsageRow, kind};

use crate::block::without_markers;
use crate::session::{Clock, Session};

/// 저절로 추천한 뒤 이만큼은 다시 보내지 않는다
pub const SUGGEST_GAP_MS: u64 = 10 * 60_000;
/// 지난 추천 뒤 사람이 쓴 글이 이만큼 달라지거나 카드가 늘어야 저절로 다시 보낸다
pub const SUGGEST_NEW_CHARS: usize = 150;
/// 이보다 짧고 목적도 비었으면 추천할 근거가 없다
const MIN_CHARS: usize = 100;
const CARDS: usize = 12;
const PARAGRAPHS: usize = 120;
/// 마지막 문단 이만큼은 길게, 그 앞은 무엇을 썼는지만 알게 짧게 보낸다
const FULL_PARAGRAPHS: usize = 30;
const FULL_CHARS: usize = 600;
const BRIEF_CHARS: usize = 80;
const ALREADY: usize = 20;
/// 화면과 기록에 남기는 근거의 길이
const BASIS_CHARS: usize = 160;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SuggestView {
    /// 마지막으로 성공한 추천(없으면 아직 받지 않음)
    pub done: Option<SuggestDone>,
    pub items: Vec<SuggestionView>,
    /// 누를 수 없는 까닭
    pub short: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SuggestDone {
    pub at: u64,
    pub model: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SuggestionView {
    /// `suggested` 이벤트 번호와 그 안의 차례. 치울 때 쓴다
    pub event: i64,
    pub index: usize,
    pub what: String,
    pub why: String,
    pub basis: Vec<BasisView>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BasisView {
    pub kind: MaterialKind,
    pub title: String,
    pub text: String,
    /// 문단 근거의 지금 자리(UTF-16 [from, to)). 고쳐 써서 없어졌으면 없음
    pub range: Option<[usize; 2]>,
}

#[derive(Debug, Clone)]
pub struct PendingSuggest {
    pub path: PathBuf,
    /// suggest 이벤트 번호
    pub id: i64,
    pub req: SuggestRequest,
    chars: usize,
    cards: usize,
}

/// suggested 이벤트. 실패면 `why`만 있다
#[derive(Serialize, Deserialize)]
struct Stored {
    suggest: i64,
    brain: String,
    model: String,
    chars: usize,
    cards: usize,
    items: Vec<Suggestion>,
    dropped: Vec<(String, String)>,
}

#[derive(PartialEq, Eq, Hash, Serialize, Deserialize)]
struct Off {
    event: i64,
    index: usize,
}

fn err(e: yeobaek_store::Error) -> String {
    format!("기록하지 못했습니다: {e}")
}

fn cut(s: &str, n: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if char_len(&s) <= n {
        return s;
    }
    format!("{}…", s.chars().take(n).collect::<String>())
}

impl Session {
    fn suggested(&self) -> Result<Vec<(i64, u64, Stored)>, String> {
        Ok(self
            .store
            .recent_events(&[kind::SUGGESTED], ALREADY)
            .map_err(err)?
            .into_iter()
            .filter_map(|e| Some((e.id, e.at, serde_json::from_str(&e.data).ok()?)))
            .collect())
    }

    fn human_chars(&self) -> usize {
        self.human_doc()
            .chars()
            .filter(|c| !c.is_whitespace())
            .count()
    }

    fn too_short(&self) -> Option<String> {
        (self.human_chars() < MIN_CHARS && self.purpose.is_blank())
            .then(|| format!("목적을 적거나 {MIN_CHARS}자 넘게 쓰면 추천할 수 있습니다."))
    }

    /// 입력이 멈췄을 때 부른다. 보낼 때가 되었으면 묶음을 만든다. `hold`가 있으면(한도, 연결 끊김, 이미 도는 중) 보내지 않는다
    pub fn take_suggest(
        &mut self,
        clock: Clock,
        hold: Option<String>,
    ) -> Result<Option<PendingSuggest>, String> {
        if !self.suggesting
            || hold.is_some()
            || self.is_out_of_sync()
            || self.too_short().is_some()
            || self
                .last_suggest
                .is_some_and(|t| clock.now_ms.saturating_sub(t) < SUGGEST_GAP_MS)
        {
            return Ok(None);
        }
        // 다시 연 글이면 지난번 추천과 견준다
        if let Some((_, at, last)) = self.suggested()?.last() {
            let grown = self.human_chars().abs_diff(last.chars) >= SUGGEST_NEW_CHARS
                || self.cards()?.len() > last.cards;
            if !grown || clock.now_ms.saturating_sub(*at) < SUGGEST_GAP_MS {
                return Ok(None);
            }
        }
        self.begin_suggest(clock, true).map(Some)
    }

    /// 재료를 모아 요청을 만든다. 요청에는 무엇을 몇 개 보냈는지만 남긴다(본문은 이미 편집 이벤트에 있다)
    pub fn begin_suggest(&mut self, clock: Clock, auto: bool) -> Result<PendingSuggest, String> {
        if let Some(why) = self.too_short() {
            return Err(why);
        }
        if self.is_out_of_sync() {
            return Err("본문을 다시 맞추는 중입니다. 잠시 뒤에 눌러 주세요".into());
        }
        let materials = self.materials(clock)?;
        let already = {
            let mut a: Vec<String> = self
                .suggested()?
                .into_iter()
                .flat_map(|(_, _, s)| s.items)
                .map(|i| i.what)
                .collect();
            a.split_off(a.len().saturating_sub(ALREADY))
        };
        let id = self
            .store
            .append_event(
                clock.now_ms,
                kind::SUGGEST,
                &json!({ "auto": auto, "materials": materials.len() }).to_string(),
            )
            .map_err(err)?;
        self.last_suggest = Some(clock.now_ms);
        Ok(PendingSuggest {
            path: self.path().to_path_buf(),
            id,
            chars: self.human_chars(),
            cards: self.cards()?.len(),
            req: SuggestRequest {
                materials,
                already,
                draft: self.tracker.doc().to_string(),
            },
        })
    }

    fn materials(&self, clock: Clock) -> Result<Vec<Material>, String> {
        let m = |kind, title: &str, text: String| Material {
            kind,
            title: title.into(),
            text,
        };
        let mut out = Vec::new();
        for (name, value) in self.purpose_view()?.fields {
            if !value.trim().is_empty() {
                out.push(m(MaterialKind::Purpose, &name, cut(&value, FULL_CHARS)));
            }
        }
        let doc = without_markers(self.tracker.doc());
        let missing = purpose_fit(&self.purpose, &doc).missing;
        if !missing.is_empty() {
            let words: Vec<&str> = missing.iter().take(12).map(String::as_str).collect();
            out.push(m(MaterialKind::Missing, "", words.join(", ")));
        }
        for p in self.store.pins().map_err(err)? {
            out.push(m(MaterialKind::Pin, "", cut(&p, FULL_CHARS)));
        }
        let all = paragraphs(&doc);
        let anchor = self.anchor(&self.now(clock)?);
        let anchor = anchor.trim();
        // 같은 문장이 여러 곳이면 마지막 것 하나만 "지금 머무는 곳"
        let here = (!anchor.is_empty())
            .then(|| all.iter().rposition(|p| p.contains(anchor)))
            .flatten();
        let skip = all.len().saturating_sub(PARAGRAPHS);
        for (i, p) in all.iter().enumerate().skip(skip) {
            let near = here == Some(i) || i + FULL_PARAGRAPHS >= all.len();
            out.push(m(
                if here == Some(i) {
                    MaterialKind::Here
                } else {
                    MaterialKind::Paragraph
                },
                "",
                cut(p, if near { FULL_CHARS } else { BRIEF_CHARS }),
            ));
        }
        for c in self
            .cards()?
            .into_iter()
            .filter(|c| !matches!(c.status, CardStatus::Bad | CardStatus::Faded))
            .take(CARDS)
        {
            let quote = c.sources.iter().find_map(|s| s.quote.clone());
            let title = c.sources.first().map_or("", |s| s.title.as_str());
            let text = [c.about, c.summary, quote.unwrap_or_default()]
                .into_iter()
                .filter(|s| !s.trim().is_empty())
                .collect::<Vec<_>>()
                .join(" / ");
            out.push(m(MaterialKind::Card, &cut(title, 80), cut(&text, 400)));
        }
        for h in self.library.iter().take(crate::library::CONTEXT_HITS) {
            out.push(m(
                MaterialKind::Library,
                &crate::library::source_label(h),
                cut(&h.text, 400),
            ));
        }
        Ok(out)
    }

    /// 답을 기록한다. 실패도 남긴다. 저절로 한 것의 사용량은 하루 한도 쪽에 이미 세었으므로 `day`를 주지 않는다
    pub fn finish_suggest(
        &mut self,
        p: &PendingSuggest,
        result: &Result<Routed<Suggestions>, BrainError>,
        day: Option<&str>,
        at_ms: u64,
    ) -> Result<SuggestView, String> {
        let data = match result {
            Err(e) => json!({ "suggest": p.id, "why": e.to_string() }).to_string(),
            Ok(r) => {
                if let Some(day) = day {
                    let u = &r.answer.usage;
                    let row = UsageRow {
                        input: u.input,
                        output: u.output,
                        cache_read: u.cache_read,
                        searches: u.searches,
                    };
                    if let Err(e) = self.store.add_usage(day, &r.brain, &r.model, &row) {
                        eprintln!("사용량을 기록하지 못했습니다: {e}");
                    }
                }
                let mut items = r.answer.items.clone();
                for b in items.iter_mut().flat_map(|i| &mut i.basis) {
                    b.text = cut(&b.text, BASIS_CHARS);
                }
                let stored = Stored {
                    suggest: p.id,
                    brain: r.brain.clone(),
                    model: r.model.clone(),
                    chars: p.chars,
                    cards: p.cards,
                    items,
                    dropped: r
                        .answer
                        .dropped
                        .iter()
                        .map(|(what, why)| (what.clone(), why.to_string()))
                        .collect(),
                };
                serde_json::to_string(&stored).map_err(|e| e.to_string())?
            }
        };
        self.store
            .append_event(at_ms, kind::SUGGESTED, &data)
            .map_err(err)?;
        match result {
            Err(e) => Err(e.to_string()),
            Ok(_) => self.suggest_view(),
        }
    }

    /// 추천 하나를 치운다. 다시 추천하지 않는다
    pub fn dismiss_suggestion(
        &mut self,
        event: i64,
        index: usize,
        at_ms: u64,
    ) -> Result<SuggestView, String> {
        let off = serde_json::to_string(&Off { event, index }).map_err(|e| e.to_string())?;
        self.store
            .append_event(at_ms, kind::SUGGEST_OFF, &off)
            .map_err(err)?;
        self.suggest_view()
    }

    pub fn suggest_view(&self) -> Result<SuggestView, String> {
        let short = self.too_short();
        let Some((event, at, last)) = self.suggested()?.pop() else {
            return Ok(SuggestView {
                done: None,
                items: vec![],
                short,
            });
        };
        let off: HashSet<Off> = self
            .store
            .recent_events(&[kind::SUGGEST_OFF], 50)
            .map_err(err)?
            .into_iter()
            .filter_map(|e| serde_json::from_str(&e.data).ok())
            .collect();
        let doc = self.tracker.doc();
        let items = last
            .items
            .into_iter()
            .enumerate()
            .filter(|(index, _)| {
                !off.contains(&Off {
                    event,
                    index: *index,
                })
            })
            .map(|(index, s)| SuggestionView {
                event,
                index,
                what: s.what,
                why: s.why,
                basis: s.basis.into_iter().map(|b| located(doc, b)).collect(),
            })
            .collect();
        Ok(SuggestView {
            done: Some(SuggestDone {
                at,
                model: last.model,
            }),
            items,
            short,
        })
    }
}

fn located(doc: &str, b: Material) -> BasisView {
    let own = matches!(b.kind, MaterialKind::Paragraph | MaterialKind::Here);
    let range = own
        .then(|| find_quote(doc, b.text.trim_end_matches('…')))
        .flatten()
        .map(|(a, z)| {
            let from = doc[..a].encode_utf16().count();
            [from, from + doc[a..z].encode_utf16().count()]
        });
    BasisView {
        kind: b.kind,
        title: b.title,
        text: b.text,
        range,
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use yeobaek_brain::proxy::{Models, NoUsage, Proxy};
    use yeobaek_core::edit::Via;
    use yeobaek_store::Store;

    use super::*;
    use crate::session::tests::edit;

    const BODY: &str = "우리 동네 느티나무가 지난봄에 베였다. 그 자리는 이제 주차장이다.\n\n\
        그해 여름 골목은 유난히 더웠다. 나무가 없어서 그랬을 것이다. 저녁이면 할머니들이 앉아 있던 평상도 함께 사라졌다.\n\n\
        구청은 뿌리가 보도블록을 들어 올려서 어쩔 수 없었다고 했다. 다른 방법은 없었을까 오래 생각했다.\n\n[[블록 1]]";
    const PURPOSE: &str = "# 목적\n\n## 한 문장으로\n\n도시의 큰 나무를 지키는 일은 더위를 견디는 가장 싼 방법이다\n\n## 다루지 않을 것\n\n\n";

    fn open(text: &str, purpose: &str) -> Session {
        let mut s = Session::with_store(
            Path::new("/없음/본문.txt"),
            Store::open_in_memory().unwrap(),
            text,
            purpose,
        );
        s.suggesting = true;
        s
    }

    fn at(now_ms: u64) -> Clock {
        Clock {
            now_ms,
            day_start_ms: 0,
        }
    }

    fn answer(p: &PendingSuggest) -> Result<Routed<Suggestions>, BrainError> {
        Proxy::connect(&Models {
            chat: "mock/echo".into(),
            auto: "mock/echo".into(),
            make: "mock/echo".into(),
            photo: String::new(),
        })
        .unwrap()
        .suggest(&p.req, false, &mut NoUsage)
    }

    #[test]
    fn suggests_with_places_in_the_draft_and_forgets_what_is_dismissed() {
        let mut s = open(BODY, PURPOSE);
        assert!(s.suggest_view().unwrap().done.is_none());
        let p = s.begin_suggest(at(10), false).unwrap();
        let kinds: Vec<_> = p.req.materials.iter().map(|m| m.kind).collect();
        assert_eq!(kinds[..2], [MaterialKind::Purpose, MaterialKind::Missing]);
        assert_eq!(
            kinds.iter().filter(|k| **k == MaterialKind::Here).count(),
            1
        );
        assert!(p.req.materials.iter().all(|m| !m.text.contains("[[블록")));

        let v = s
            .finish_suggest(&p, &answer(&p), Some("2026-12-23"), 20)
            .unwrap();
        assert_eq!(v.done.as_ref().unwrap().model, "echo");
        assert_eq!(v.items.len(), 2, "근거 없는 것은 버렸다");
        let b = v
            .items
            .iter()
            .flat_map(|i| &i.basis)
            .find(|b| b.range.is_some())
            .expect("문단 근거");
        let [x, y] = b.range.unwrap();
        let units: Vec<u16> = s.tracker.doc().encode_utf16().collect();
        assert_eq!(String::from_utf16(&units[x..y]).unwrap(), b.text);
        let usage = s.store.usage_on("2026-12-23").unwrap();
        assert_eq!(usage.len(), 1);

        let first = v.items[0].clone();
        let v = s.dismiss_suggestion(first.event, first.index, 30).unwrap();
        assert_eq!(v.items.len(), 1);

        // 다시 받을 때 이미 낸 것을 알리고, 같은 것이 오면 버린다. 화면은 새 답이다
        let p = s.begin_suggest(at(40), false).unwrap();
        assert!(p.req.already.contains(&first.what));
        let v = s
            .finish_suggest(&p, &answer(&p), Some("2026-12-23"), 50)
            .unwrap();
        assert!(v.items.iter().all(|i| i.what != first.what));
        assert_eq!(v.done.unwrap().at, 50);
    }

    #[test]
    fn runs_by_itself_only_when_on_rested_and_grown() {
        let mut s = open(BODY, PURPOSE);
        s.suggesting = false;
        assert!(s.take_suggest(at(1), None).unwrap().is_none(), "꺼져 있다");
        s.suggesting = true;
        let held = s.take_suggest(at(1), Some("over_budget".into())).unwrap();
        assert!(held.is_none(), "하루 한도");
        let p = s.take_suggest(at(1), None).unwrap().expect("처음");
        s.finish_suggest(&p, &answer(&p), None, 2).unwrap();
        assert!(s.store.usage_on("2026-12-23").unwrap().is_empty());

        let later = SUGGEST_GAP_MS + 10;
        assert!(
            s.take_suggest(at(later), None).unwrap().is_none(),
            "그대로다"
        );
        s.record(
            &[edit(3, 0, "", &"새로 쓴 글이다. ".repeat(30), Via::Type)],
            None,
        )
        .unwrap();
        assert!(s.take_suggest(at(100), None).unwrap().is_none(), "이르다");
        assert!(s.take_suggest(at(later), None).unwrap().is_some());
    }

    #[test]
    fn failure_keeps_the_last_answer_and_empty_docs_ask_nothing() {
        let mut s = open(BODY, PURPOSE);
        let p = s.begin_suggest(at(10), false).unwrap();
        s.finish_suggest(&p, &answer(&p), None, 20).unwrap();
        let p = s.begin_suggest(at(30), false).unwrap();
        s.finish_suggest(&p, &Err(BrainError::Refused), None, 40)
            .unwrap_err();
        assert_eq!(s.suggest_view().unwrap().done.unwrap().at, 20);

        let mut s = open("짧다.", "");
        assert!(s.suggest_view().unwrap().short.is_some());
        assert!(s.begin_suggest(at(1), false).is_err());
        assert!(s.take_suggest(at(1), None).unwrap().is_none());
    }
}
