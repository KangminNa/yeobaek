//! 반박과 검토 보기.
//!
//! 검토 보기를 켜면, 입력이 멈출 때 반박할 주장을 고르고(`core::claim`: 망설임 × 중심성, 사람이 쓴 문장만)
//! 아직 검토하지 않은 위 주장 몇 개를 두뇌에 보낸다. 두뇌는 주장마다 틀렸다고 가정하고 반례, 숨은 전제, 다른 설명,
//! 과한 일반화, 흐린 정의를 찾고, "당신이 맞으려면" 조건을 단다. 결정적인 반박이 없으면 견딘 주장이다.
//!
//! - 켰을 때만 돈다. 끄면 부르지도 보여주지도 않는다(기획서 "검토 보기(켰을 때만)").
//! - 자동 수집 두뇌와 그 하루 한도를 쓴다(사용자가 부르지 않았는데 나가는 호출이다). 한 번에 하나, 1분에 한 번까지.
//! - 같은 문장은 다시 검토하지 않는다. 문장을 고치면 새 문장이라 다시 후보가 된다. 고친 일은 `edited_after`에 남는다.
//! - 반박은 차단 함수를 지난다(주장을 되풀이하거나 고쳐 쓴 글은 버린다).
//! - 두뇌에 가는 것: 목적, 고정한 결정, 주장, 그 주장이 있는 문단, 모은 자료, 서재 조각. 망설인 흔적(지운 글)과 점수는 가지 않는다.
//! - 결과는 글별 기록의 claims 표에, 요청과 답은 review·reviewed 이벤트에 남는다.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::json;
use yeobaek_brain::proxy::Routed;
use yeobaek_brain::{BrainError, ContextPart, Judged, Point, ReviewRequest};
use yeobaek_core::card::CardStatus;
use yeobaek_core::claim::{self, Claim};
use yeobaek_core::text::{paragraphs, sentence_hash};
use yeobaek_store::{ClaimRow, kind};

use crate::session::{Clock, Session, enum_name};
use crate::talk::ContextItem;

/// 점수 위에서 이만큼 안에서 고른다
pub const REVIEW_TOP: usize = 5;
/// 한 번에 검토하는 주장 수
pub const REVIEW_BATCH: usize = 3;
/// 검토를 보낸 뒤 이만큼은 다시 보내지 않는다
pub const REVIEW_GAP_MS: u64 = 60_000;
/// 이보다 점수가 낮은 문장(목적과 안 겹치고, 뒤에서 기대지 않고, 망설이지도 않음)은 검토하지 않는다
pub const MIN_SCORE: f32 = 0.3;
/// 맥락에 넣는 카드 수
const CONTEXT_CARDS: usize = 6;

/// 검토 보기 화면
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ReviewView {
    pub on: bool,
    /// 본문에 지금 있는, 검토를 마친 주장. 본문 차례대로
    pub claims: Vec<ClaimView>,
    /// 아직 검토하지 않은 후보 수
    pub waiting: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ClaimView {
    pub hash: String,
    pub sentence: String,
    /// 편집기 위치(UTF-16 [from, to))
    pub range: [usize; 2],
    /// 견딘 주장
    pub holds: bool,
    pub points: Vec<Point>,
    pub conditions: Vec<String>,
}

/// 검토 한 번에 두뇌로 갈 것과 돌아왔을 때 쓸 것
#[derive(Debug, Clone)]
pub struct PendingReview {
    /// 어느 글인가. 돌아왔을 때 다른 글이 열려 있으면 버린다
    pub path: PathBuf,
    /// review 이벤트 번호
    pub id: i64,
    pub claims: Vec<Claim>,
    pub req: ReviewRequest,
}

/// claims.critique에 넣는 꼴
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Stored {
    at: u64,
    review: i64,
    model: String,
    /// 두뇌가 이 주장에 답하지 않았다(또는 걸러서 남은 것이 없다)
    #[serde(default)]
    missing: bool,
    #[serde(default)]
    holds: bool,
    #[serde(default)]
    points: Vec<Point>,
    #[serde(default)]
    conditions: Vec<String>,
}

fn err(e: yeobaek_store::Error) -> String {
    format!("기록하지 못했습니다: {e}")
}

impl Session {
    /// 반박 후보, 점수 순. 사본이 어긋났으면 비운다(자리를 믿을 수 없다)
    pub(crate) fn claims_now(&self) -> Vec<Claim> {
        if self.is_out_of_sync() {
            return Vec::new();
        }
        claim::claims(
            self.tracker.doc(),
            &self.human_doc(),
            &self.purpose,
            &self.marks,
        )
    }

    fn reviewed(&self) -> Result<HashMap<String, ClaimRow>, String> {
        Ok(self
            .store
            .claims()
            .map_err(err)?
            .into_iter()
            .map(|r| (r.sentence_hash.clone(), r))
            .collect())
    }

    pub fn set_reviewing(&mut self, on: bool) {
        self.reviewing = on;
    }

    /// 지금 본문에 있는 검토한 주장(반박 있음, 견딤)과 기다리는 후보 수
    pub fn review_view(&self) -> Result<ReviewView, String> {
        let current = self.claims_now();
        let rows = self.reviewed()?;
        let waiting = candidates(&current, &rows).len();
        let mut claims: Vec<ClaimView> = current
            .iter()
            .filter_map(|c| {
                let stored: Stored =
                    serde_json::from_str(rows.get(&c.hash)?.critique.as_deref()?).ok()?;
                (!stored.missing).then(|| ClaimView {
                    hash: c.hash.clone(),
                    sentence: c.sentence.clone(),
                    range: c.range,
                    holds: stored.holds,
                    points: stored.points,
                    conditions: stored.conditions,
                })
            })
            .collect();
        claims.sort_by_key(|c| c.range[0]);
        Ok(ReviewView {
            on: self.reviewing,
            claims,
            waiting,
        })
    }

    /// 멈췄을 때 부른다. 켜져 있고, 쉬는 중이 아니고, 검토하지 않은 후보가 있으면 묶음을 만든다.
    /// `force`면 쉬는 시간을 보지 않는다(검토 보기를 막 켰을 때).
    /// `hold`가 있으면(한도, 연결 끊김, 이미 검토 중) 보내지 않고 쉬는 시간만 다시 센다
    pub fn take_review(
        &mut self,
        clock: Clock,
        hold: Option<String>,
        force: bool,
    ) -> Result<Option<PendingReview>, String> {
        if !self.reviewing || self.is_out_of_sync() {
            return Ok(None);
        }
        if !force
            && self
                .last_review
                .is_some_and(|t| clock.now_ms.saturating_sub(t) < REVIEW_GAP_MS)
        {
            return Ok(None);
        }
        let current = self.claims_now();
        let rows = self.reviewed()?;
        let picked: Vec<Claim> = candidates(&current, &rows)
            .into_iter()
            .take(REVIEW_BATCH)
            .collect();
        if picked.is_empty() {
            return Ok(None);
        }
        self.last_review = Some(clock.now_ms);
        if hold.is_some() {
            return Ok(None);
        }

        let basis: Vec<_> = picked
            .iter()
            .map(|c| {
                json!({
                    "hash": c.hash,
                    "sentence": c.sentence,
                    "hesitation": c.hesitation,
                    "centrality": c.centrality,
                    "score": c.score,
                })
            })
            .collect();
        let id = self
            .store
            .append_event(
                clock.now_ms,
                kind::REVIEW,
                &json!({ "claims": basis, "force": force }).to_string(),
            )
            .map_err(err)?;

        let doc = self.tracker.doc().to_string();
        let req = ReviewRequest {
            purpose: self.purpose.raw.clone(),
            pins: self.store.pins().map_err(err)?,
            claims: picked.iter().map(|c| c.sentence.clone()).collect(),
            context: self.review_context_parts(&picked)?,
            draft: doc,
        };
        Ok(Some(PendingReview {
            path: self.path().to_path_buf(),
            id,
            claims: picked,
            req,
        }))
    }

    /// 주장이 있는 문단, 모은 자료, 서재 조각
    fn review_context_parts(&self, picked: &[Claim]) -> Result<Vec<ContextPart>, String> {
        let mut out = Vec::new();
        let mut paras: Vec<String> = Vec::new();
        for p in paragraphs(self.tracker.doc()) {
            let flat = p.split_whitespace().collect::<Vec<_>>().join(" ");
            if picked.iter().any(|c| flat.contains(&c.sentence)) && !paras.contains(&p) {
                paras.push(p);
            }
        }
        if !paras.is_empty() {
            out.push(ContextPart {
                tag: "paragraphs".into(),
                body: paras.join("\n\n"),
            });
        }
        let cards: Vec<String> = self
            .cards()?
            .into_iter()
            .filter(|c| !matches!(c.status, CardStatus::Bad | CardStatus::Faded))
            .take(CONTEXT_CARDS)
            .map(|c| {
                let src = c
                    .sources
                    .iter()
                    .map(|s| format!("{} <{}>", s.title, s.locator))
                    .collect::<Vec<_>>()
                    .join("; ");
                format!(
                    "[{}] {}: {} (출처: {src})",
                    enum_name(&c.kind),
                    c.about,
                    c.summary
                )
            })
            .collect();
        if !cards.is_empty() {
            out.push(ContextPart {
                tag: "cards".into(),
                body: cards.join("\n"),
            });
        }
        let hits: Vec<_> = self
            .library
            .iter()
            .take(crate::library::CONTEXT_HITS)
            .cloned()
            .collect();
        if !hits.is_empty() {
            out.push(ContextPart {
                tag: "library".into(),
                body: crate::library::context_body(&hits),
            });
        }
        Ok(out)
    }

    /// 검토 결과를 claims 표에 넣는다. 보낸 주장은 답이 없어도 넣는다(같은 문장을 다시 보내지 않게).
    /// 실패하면 넣지 않는다(다음에 다시 보낸다). 반박이나 견딤을 받은 주장 수를 돌려준다
    pub fn add_review(
        &mut self,
        p: &PendingReview,
        result: &Result<Routed<Judged>, BrainError>,
        at_ms: u64,
    ) -> Result<usize, String> {
        let routed = match result {
            Ok(r) => r,
            Err(e) => {
                self.store
                    .append_event(
                        at_ms,
                        kind::REVIEWED,
                        &json!({ "review": p.id, "why": e.to_string() }).to_string(),
                    )
                    .map_err(err)?;
                return Ok(0);
            }
        };
        let model = format!("{}/{}", routed.brain, routed.model);
        let mut got = 0;
        for (i, c) in p.claims.iter().enumerate() {
            let critique = routed.answer.critiques.iter().find(|k| k.claim == i + 1);
            let stored = Stored {
                at: at_ms,
                review: p.id,
                model: model.clone(),
                missing: critique.is_none(),
                holds: critique.is_some_and(|k| k.holds),
                points: critique.map(|k| k.points.clone()).unwrap_or_default(),
                conditions: critique.map(|k| k.conditions.clone()).unwrap_or_default(),
            };
            got += usize::from(critique.is_some());
            self.store
                .save_claim(&ClaimRow {
                    sentence_hash: c.hash.clone(),
                    sentence: c.sentence.clone(),
                    hesitation: c.hesitation as f64,
                    centrality: c.centrality as f64,
                    critique: serde_json::to_string(&stored).ok(),
                    survived: critique.map(|k| k.holds),
                    edited_after: None,
                })
                .map_err(err)?;
        }
        let blocked: Vec<_> = routed
            .answer
            .blocked
            .iter()
            .map(|(text, why)| json!({ "text": text, "why": why }))
            .collect();
        self.store
            .append_event(
                at_ms,
                kind::REVIEWED,
                &json!({
                    "review": p.id,
                    "model": model,
                    "critiques": routed.answer.critiques,
                    "blocked": blocked,
                })
                .to_string(),
            )
            .map_err(err)?;
        Ok(got)
    }

    /// 검토한 문장이 본문에서 사라졌으면(고쳐 씀) 그 때를 남긴다
    pub(crate) fn note_edited_claims(&self, at_ms: u64) -> Result<(), String> {
        let doc = self.tracker.doc();
        let here: HashSet<String> = claim::sentence_spans(doc)
            .into_iter()
            .map(|(a, b)| sentence_hash(&doc[a..b]))
            .collect();
        for r in self.store.claims().map_err(err)? {
            if r.edited_after.is_none() && r.critique.is_some() && !here.contains(&r.sentence_hash)
            {
                self.store
                    .mark_claim_edited(&r.sentence_hash, at_ms)
                    .map_err(err)?;
            }
        }
        Ok(())
    }

    /// 대화·써줘 맥락의 "반박 N", "견딘 주장 N"(검토 보기를 켰을 때만. 보이는 것이 맥락이다)
    pub(crate) fn review_context(&self) -> Result<Vec<(ContextItem, ContextPart)>, String> {
        if !self.reviewing {
            return Ok(Vec::new());
        }
        let view = self.review_view()?;
        let mut out = Vec::new();
        let (held, open): (Vec<_>, Vec<_>) = view.claims.iter().partition(|c| c.holds);
        if !open.is_empty() {
            let body = open
                .iter()
                .map(|c| {
                    let mut s = format!("주장: {}", c.sentence);
                    for p in &c.points {
                        s.push_str(&format!("\n- [{}] {}", point_label(p), p.text));
                    }
                    for k in &c.conditions {
                        s.push_str(&format!("\n- 당신이 맞으려면: {k}"));
                    }
                    s
                })
                .collect::<Vec<_>>()
                .join("\n\n");
            out.push((
                ContextItem {
                    key: "critiques",
                    label: format!("반박 {}", open.len()),
                    fixed: false,
                    ranges: open.iter().map(|c| c.range).collect(),
                },
                ContextPart {
                    tag: "critiques".into(),
                    body,
                },
            ));
        }
        if !held.is_empty() {
            let body = held
                .iter()
                .map(|c| format!("- {}", c.sentence))
                .collect::<Vec<_>>()
                .join("\n");
            out.push((
                ContextItem {
                    key: "survived",
                    label: format!("견딘 주장 {}", held.len()),
                    fixed: false,
                    ranges: held.iter().map(|c| c.range).collect(),
                },
                ContextPart {
                    tag: "survived".into(),
                    body,
                },
            ));
        }
        Ok(out)
    }
}

/// 아직 검토하지 않은 위 후보
fn candidates(current: &[Claim], rows: &HashMap<String, ClaimRow>) -> Vec<Claim> {
    current
        .iter()
        .filter(|c| c.score >= MIN_SCORE)
        .take(REVIEW_TOP)
        .filter(|c| !rows.contains_key(&c.hash))
        .cloned()
        .collect()
}

fn point_label(p: &Point) -> &'static str {
    use yeobaek_brain::PointKind::*;
    match p.kind {
        Counterexample => "반례",
        HiddenPremise => "숨은 전제",
        Alternative => "다른 설명",
        Overgeneralization => "과한 일반화",
        VagueDefinition => "흐린 정의",
    }
}

#[cfg(test)]
mod tests {
    use yeobaek_brain::proxy::{Models, NoUsage, Proxy};
    use yeobaek_core::edit::Via;

    use super::*;
    use crate::session::tests::{clock, edit, session, type_at_end};

    const DOC: &str = "긴 문맥에서 모델은 가운데에 놓인 정보를 거의 쓰지 못한다. \
                       그래서 가운데 정보는 늘 앞이나 뒤로 옮겨야 한다. \
                       이 글은 가운데 정보 문제를 위치 인코딩으로 설명한다.";

    fn proxy() -> Proxy {
        Proxy::connect(&Models {
            chat: "mock/echo".into(),
            auto: "mock/echo".into(),
            make: "mock/echo".into(),
            photo: String::new(),
        })
        .unwrap()
    }

    fn reviewing(text: &str) -> Session {
        let mut s = session("");
        s.purpose = yeobaek_core::purpose::Purpose::parse(
            "## 한 문장으로\n긴 문맥 모델은 가운데 정보를 위치 인코딩 때문에 놓친다\n",
        );
        type_at_end(&mut s, 1, text);
        s.set_reviewing(true);
        s
    }

    #[test]
    fn marks_come_back_when_the_doc_is_opened_again() {
        let store = yeobaek_store::Store::open_in_memory().unwrap();
        let data = json!({
            "signal": { "kind": "deleted", "text": "아마 틀림없이" },
            "weight": 1.5,
            "sentence": "이 글은 설명한다.",
        });
        store
            .append_event(1, kind::SIGNAL, &data.to_string())
            .unwrap();
        let old =
            json!({ "signal": { "kind": "deleted", "text": "문장 없는 옛 기록" }, "weight": 1.5 });
        store
            .append_event(2, kind::SIGNAL, &old.to_string())
            .unwrap();
        let s = Session::with_store(std::path::Path::new("/없음/본문.txt"), store, "", "");
        assert_eq!(
            s.marks,
            vec![claim::Mark {
                sentence: "이 글은 설명한다.".into(),
                deleted: "아마 틀림없이".into(),
            }]
        );
    }

    #[test]
    fn nothing_is_sent_while_review_is_off() {
        let mut s = session("");
        type_at_end(&mut s, 1, DOC);
        assert!(s.take_review(clock(10_000), None, true).unwrap().is_none());
        assert!(s.review_context().unwrap().is_empty());
        assert_eq!(s.store.event_count(kind::REVIEW).unwrap(), 0);
    }

    #[test]
    fn claims_are_reviewed_once_shown_and_go_into_context() {
        let mut s = reviewing(DOC);
        let p = s.take_review(clock(10_000), None, true).unwrap().unwrap();
        assert_eq!(p.claims.len(), 3);
        assert_eq!(p.req.claims.len(), 3);
        // 지운 흔적과 점수는 두뇌로 가지 않는다
        let sent = serde_json::to_string(&p.req).unwrap();
        assert!(
            !sent.contains("hesitation") && !sent.contains("draft"),
            "{sent}"
        );
        assert!(p.req.context.iter().any(|c| c.tag == "paragraphs"));

        let result = proxy().review(&p.req, &mut NoUsage);
        assert_eq!(s.add_review(&p, &result, 11_000).unwrap(), 3);

        let view = s.review_view().unwrap();
        assert_eq!(view.claims.len(), 3);
        assert_eq!(view.waiting, 0);
        let objected: Vec<_> = view.claims.iter().filter(|c| !c.holds).collect();
        assert_eq!(objected.len(), 1);
        assert_eq!(objected[0].points.len(), 1, "주장을 되풀이한 반박은 걸렀다");
        let units: Vec<u16> = s.tracker.doc().encode_utf16().collect();
        let c = &view.claims[0];
        assert_eq!(
            String::from_utf16(&units[c.range[0]..c.range[1]]).unwrap(),
            c.sentence
        );

        // 같은 문장은 다시 보내지 않는다
        assert!(s.take_review(clock(200_000), None, true).unwrap().is_none());

        let ctx = s.review_context().unwrap();
        let labels: Vec<_> = ctx.iter().map(|(i, _)| i.label.as_str()).collect();
        assert_eq!(labels, vec!["반박 1", "견딘 주장 2"]);
        assert!(ctx[0].1.body.contains("당신이 맞으려면"));
        assert_eq!(ctx[0].0.ranges, vec![objected[0].range]);

        let reviewed = s.store.recent_events(&[kind::REVIEWED], 1).unwrap();
        assert!(
            reviewed[0].data.contains("\"blocked\":[{"),
            "걸러 낸 반박도 남긴다"
        );
    }

    #[test]
    fn edited_claim_is_noted_and_becomes_a_new_candidate() {
        let mut s = reviewing(DOC);
        let p = s.take_review(clock(10_000), None, true).unwrap().unwrap();
        let result = proxy().review(&p.req, &mut NoUsage);
        s.add_review(&p, &result, 11_000).unwrap();

        // 첫 문장 끝("못한다.")을 "못할 때가 많다."로 고친다
        let doc = s.tracker.doc().to_string();
        let at = doc.find("못한다.").unwrap();
        let pos = doc[..at].encode_utf16().count();
        s.record(
            &[edit(20_000, pos, "못한다.", "못할 때가 많다.", Via::Type)],
            Some(clock(30_000)),
        )
        .unwrap();
        let rows = s.store.claims().unwrap();
        assert_eq!(
            rows.iter()
                .filter(|r| r.edited_after == Some(30_000))
                .count(),
            1
        );
        assert_eq!(s.review_view().unwrap().claims.len(), 2);

        // 쉬는 중에는 보내지 않고, 지나면 고친 문장만 보낸다
        assert!(s.take_review(clock(40_000), None, false).unwrap().is_none());
        let again = s.take_review(clock(100_000), None, false).unwrap().unwrap();
        assert_eq!(
            again.req.claims,
            vec!["긴 문맥에서 모델은 가운데에 놓인 정보를 거의 쓰지 못할 때가 많다.".to_string()]
        );
    }

    #[test]
    fn held_or_failed_review_is_sent_again_later() {
        let mut s = reviewing(DOC);
        assert!(
            s.take_review(clock(10_000), Some("over_budget".into()), true)
                .unwrap()
                .is_none()
        );
        assert!(
            s.take_review(clock(20_000), None, false).unwrap().is_none(),
            "쉬는 중"
        );
        let p = s.take_review(clock(80_000), None, false).unwrap().unwrap();
        s.add_review(&p, &Err(BrainError::RateLimited), 81_000)
            .unwrap();
        assert!(s.store.claims().unwrap().is_empty());
        assert!(
            s.take_review(clock(150_000), None, false)
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn hesitation_is_recorded_with_its_sentence_and_raises_the_score() {
        let mut s = reviewing("");
        type_at_end(&mut s, 1, DOC);
        // 셋째 문장 끝에서 표현을 쳤다가 지운다
        let phrase = " 아마 틀림없이 언제나 그렇다";
        type_at_end(&mut s, 2, phrase);
        let start = s.tracker.doc().encode_utf16().count() - phrase.encode_utf16().count();
        let dels: Vec<_> = phrase
            .char_indices()
            .rev()
            .map(|(i, c)| {
                edit(
                    3,
                    start + phrase[..i].encode_utf16().count(),
                    &c.to_string(),
                    "",
                    Via::Delete,
                )
            })
            .collect();
        s.record(&dels, Some(clock(10_000))).unwrap();
        assert_eq!(s.marks.len(), 1);
        let ev = s.store.recent_events(&[kind::SIGNAL], 5).unwrap();
        assert!(ev.iter().any(|e| e.data.contains("\"sentence\"")));
        let top = &s.claims_now()[0];
        assert!(top.sentence.starts_with("이 글은"), "{top:?}");
        assert!(top.hesitation > 1.0);
    }
}
