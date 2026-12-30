//! 곧 필요할 자료: 다음 문장이 아니라 다음 주제를 예측해 자료를 접어 둔다. 적중률을 남긴다.
//!
//! - 예측은 차면 보내기의 두뇌가 카드와 함께 낸다(따로 부르지 않는다. 비용은 수집 한 번 안에 든다).
//!   예측한 주제를 위해 찾은 카드(`next`)는 그 예측에 묶인다. 앱은 예측마다 서재에서도 모델 없이 찾아 묶는다.
//! - 묶인 카드는 "모은 것"에 바로 나오지 않고 패널 "미리 찾아 둔 자료"의 예측 아래에 접혀 있다.
//!   사람이 그 주제를 쓰기 시작하면(새 문단에 주제 낱말) 적중이고, 카드는 "모은 것"으로 나온다.
//!   새 문단이 여섯 지나도록 안 나오면 빗나감이고, 카드는 "모은 것" 맨 아래로 간다(찾은 자료를 버리지 않는다).
//! - 판정은 모델 없이 멈출 때 한다(`core::predict`). 적중과 빗나감은 predictions 표와 이벤트에 남는다.
//! - 대화·써줘 맥락에는 접힌 카드가 들어가지 않는다(패널 "모은 것"에 보이는 카드만 맥락이다).

use std::collections::{HashMap, HashSet};

use serde::Serialize;
use serde_json::{Value, json};
use yeobaek_brain::Gathered;
use yeobaek_core::card::{Card, CardStatus};
use yeobaek_core::predict::{self, Outcome};
use yeobaek_store::{PredictionRow, kind};

use crate::library::LibraryAsk;
use crate::session::{Session, err};

/// 열어 둘 수 있는 예측 수. 넘으면 새 예측을 받지 않는다(맞을지 모르는 것을 쌓아 두지 않는다)
pub const MAX_OPEN: usize = 4;
/// 패널에 보이는 지난 예측 수
const RECENT: usize = 3;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PredictView {
    /// 아직 열린 예측, 최근 것부터
    pub open: Vec<PredictionView>,
    pub hits: usize,
    pub missed: usize,
    /// 최근에 닫힌 예측, 최근 것부터
    pub recent: Vec<Resolved>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PredictionView {
    pub id: i64,
    pub topic: String,
    pub why: String,
    pub terms: Vec<String>,
    pub at: u64,
    /// 미리 찾아 접어 둔 카드
    pub cards: Vec<Card>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Resolved {
    pub topic: String,
    pub hit: bool,
    pub at: u64,
    /// 이 주제로 찾아 둔 카드 수
    pub cards: usize,
}

/// 카드가 묶인 예측 번호(계기의 `predict`)
pub(crate) fn predict_of(trigger_reason: &str) -> Option<i64> {
    serde_json::from_str::<Value>(trigger_reason)
        .ok()?
        .get("predict")?
        .as_i64()
}

impl Session {
    /// "모은 것"의 카드를 둘로: (바로 모은 것과 적중한 예측의 것, 빗나간 예측의 것). 저마다 최근 것부터.
    /// 열린 예측에 묶인 카드는 접혀 있어 빠진다
    pub(crate) fn split_cards(&self) -> Result<(Vec<Card>, Vec<Card>), String> {
        let status: HashMap<i64, String> = self
            .store
            .predictions()
            .map_err(err)?
            .into_iter()
            .map(|p| (p.id, p.status))
            .collect();
        let (mut ready, mut missed) = (Vec::new(), Vec::new());
        for c in self.all_cards()? {
            let of = predict_of(&c.trigger_reason).and_then(|id| status.get(&id));
            match of.map(String::as_str) {
                // 치운 것은 접어 두지 않고 "치운 자료"로 보낸다. 새로 모은 것으로는 세지 않는다
                Some("open") if c.status == CardStatus::Bad => missed.push(c),
                Some("open") => {}
                Some("missed") => missed.push(c),
                _ => ready.push(c),
            }
        }
        Ok((ready, missed))
    }

    /// 수집 결과의 예측을 넣는다. 같은 주제가 이미 열려 있으면 그 번호를 쓴다.
    /// 두뇌 번호(1부터)마다 예측 번호를 돌려준다(받지 않았으면 `None`). 새 예측은 서재에서 찾을 것으로 남긴다
    pub(crate) fn add_predictions(
        &mut self,
        g: &Gathered,
        model: &str,
        anchor: &str,
        at_ms: u64,
    ) -> Result<Vec<Option<i64>>, String> {
        let rows = self.store.predictions().map_err(err)?;
        // (번호, 정렬한 주제 낱말, 주제): 낱말은 순서와 상관없이 비교한다
        let sorted = |mut w: Vec<String>| {
            w.sort();
            w
        };
        let mut open: Vec<(i64, Vec<String>, String)> = rows
            .iter()
            .filter(|p| p.status == "open")
            .map(|p| (p.id, sorted(terms_of(p)), p.topic.trim().to_string()))
            .collect();
        let baseline = json!(predict::paragraph_keys(&self.human_doc())).to_string();
        let mut out = Vec::new();
        for n in &g.next {
            let words = predict::topic_words(&n.terms);
            if words.is_empty() {
                out.push(None);
                continue;
            }
            let key = sorted(words.clone());
            let same = open
                .iter()
                .find(|(_, w, topic)| *w == key || topic == n.topic.trim());
            if let Some((id, _, _)) = same {
                out.push(Some(*id));
                continue;
            }
            if open.len() >= MAX_OPEN {
                out.push(None);
                continue;
            }
            let id = self
                .store
                .add_prediction(&PredictionRow {
                    at: at_ms,
                    topic: n.topic.trim().to_string(),
                    why: n.why.trim().to_string(),
                    terms: json!(n.terms).to_string(),
                    baseline: baseline.clone(),
                    model: model.to_string(),
                    ..Default::default()
                })
                .map_err(err)?;
            self.store
                .append_event(
                    at_ms,
                    kind::PREDICTED,
                    &json!({ "id": id, "topic": n.topic, "terms": n.terms, "model": model })
                        .to_string(),
                )
                .map_err(err)?;
            self.predicted_due.push(LibraryAsk {
                terms: words.clone(),
                anchor: anchor.to_string(),
                reason: json!({ "predict": id }),
            });
            open.push((id, key, n.topic.trim().to_string()));
            out.push(Some(id));
        }
        Ok(out)
    }

    /// 새로 예측한 주제: 서재에서 모델 없이 찾아 묶을 것
    pub fn take_predicted_due(&mut self) -> Vec<LibraryAsk> {
        std::mem::take(&mut self.predicted_due)
    }

    /// 멈출 때 부른다. 열린 예측이 맞았는지, 빗나갔는지 본다(사람이 쓴 문단만)
    pub(crate) fn judge_predictions(&mut self, at_ms: u64) -> Result<(), String> {
        let human = self.human_doc();
        for p in self.store.predictions().map_err(err)? {
            if p.status != "open" {
                continue;
            }
            let baseline: HashSet<String> = serde_json::from_str::<Vec<String>>(&p.baseline)
                .unwrap_or_default()
                .into_iter()
                .collect();
            let (status, k) = match predict::judge(&baseline, &human, &terms_of(&p)) {
                Outcome::Open { .. } => continue,
                Outcome::Hit { .. } => ("hit", kind::PREDICTION_HIT),
                Outcome::Missed => ("missed", kind::PREDICTION_MISSED),
            };
            if self
                .store
                .resolve_prediction(p.id, status, at_ms)
                .map_err(err)?
            {
                // 적중까지 걸린 시간은 이 컴퓨터의 기록에만 남는다
                self.store
                    .append_event(
                        at_ms,
                        k,
                        &json!({ "id": p.id, "after_ms": at_ms.saturating_sub(p.at) }).to_string(),
                    )
                    .map_err(err)?;
            }
        }
        Ok(())
    }

    /// 패널 "미리 찾아 둔 자료"
    pub fn predictions_view(&self) -> Result<PredictView, String> {
        let rows = self.store.predictions().map_err(err)?;
        let cards = self.all_cards()?;
        let of =
            |c: &Card, id| c.status != CardStatus::Bad && predict_of(&c.trigger_reason) == Some(id);
        let open = rows
            .iter()
            .rev()
            .filter(|p| p.status == "open")
            .map(|p| PredictionView {
                id: p.id,
                topic: p.topic.clone(),
                why: p.why.clone(),
                terms: serde_json::from_str(&p.terms).unwrap_or_default(),
                at: p.at,
                cards: cards.iter().filter(|c| of(c, p.id)).cloned().collect(),
            })
            .collect();
        let mut closed: Vec<&PredictionRow> = rows.iter().filter(|p| p.status != "open").collect();
        closed.sort_by_key(|p| std::cmp::Reverse(p.resolved_at.unwrap_or(p.at)));
        Ok(PredictView {
            open,
            hits: closed.iter().filter(|p| p.status == "hit").count(),
            missed: closed.iter().filter(|p| p.status == "missed").count(),
            recent: closed
                .iter()
                .take(RECENT)
                .map(|p| Resolved {
                    topic: p.topic.clone(),
                    hit: p.status == "hit",
                    at: p.resolved_at.unwrap_or(p.at),
                    cards: cards.iter().filter(|c| of(c, p.id)).count(),
                })
                .collect(),
        })
    }
}

fn terms_of(p: &PredictionRow) -> Vec<String> {
    predict::topic_words(&serde_json::from_str::<Vec<String>>(&p.terms).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use yeobaek_brain::NextDraft;

    use super::*;
    use crate::session::tests::{clock, session, type_at_end};

    fn next(topic: &str, terms: &[&str]) -> NextDraft {
        NextDraft {
            topic: topic.into(),
            why: "목적에 있다".into(),
            terms: terms.iter().map(|t| t.to_string()).collect(),
        }
    }

    fn gathered(next: Vec<NextDraft>) -> Gathered {
        Gathered {
            next,
            ..Default::default()
        }
    }

    #[test]
    fn same_topics_are_merged_and_open_predictions_are_capped() {
        let mut s = session("서론이다.");
        let ids = s
            .add_predictions(
                &gathered(vec![
                    next("위치 인코딩", &["위치", "인코딩"]),
                    next("인코딩 위치", &["인코딩은", "위치"]),
                    next("빈 것", &["다"]),
                ]),
                "mock/echo",
                "",
                1,
            )
            .unwrap();
        assert_eq!(ids[0], ids[1], "낱말이 같으면 같은 예측");
        assert_eq!(ids[2], None, "주제 낱말이 없으면 받지 않는다");
        let more: Vec<_> = (0..5)
            .map(|i| next(&format!("주제{i}"), &[&format!("낱말{i}")]))
            .collect();
        let ids = s
            .add_predictions(&gathered(more), "mock/echo", "", 2)
            .unwrap();
        assert_eq!(ids.iter().filter(|i| i.is_some()).count(), MAX_OPEN - 1);
        assert_eq!(s.predictions_view().unwrap().open.len(), MAX_OPEN);
        assert_eq!(s.take_predicted_due().len(), MAX_OPEN);
        assert_eq!(
            s.store.event_count(kind::PREDICTED).unwrap(),
            MAX_OPEN as i64
        );
    }

    #[test]
    fn prediction_misses_after_six_paragraphs_and_its_cards_go_last() {
        let mut s = session("서론이다.");
        let ids = s
            .add_predictions(
                &gathered(vec![next("위치 인코딩", &["위치 인코딩"])]),
                "m",
                "",
                1,
            )
            .unwrap();
        // 묶인 카드(서재에서 찾은 것 등)
        s.store
            .add_card(&yeobaek_store::CardRow {
                id: "c1".into(),
                created_at: 5,
                kind: "related".into(),
                status: "new".into(),
                sources: "[]".into(),
                trigger_reason: json!({ "via": "library", "predict": ids[0] }).to_string(),
                ..Default::default()
            })
            .unwrap();
        // 그보다 먼저 바로 모은 카드
        s.store
            .add_card(&yeobaek_store::CardRow {
                id: "c0".into(),
                kind: "related".into(),
                status: "new".into(),
                sources: "[]".into(),
                trigger_reason: "{}".into(),
                ..Default::default()
            })
            .unwrap();
        let ids = |cards: Vec<Card>| cards.into_iter().map(|c| c.id).collect::<Vec<_>>();
        assert_eq!(ids(s.cards().unwrap()), ["c0"]);
        for i in 0..7 {
            type_at_end(&mut s, 10 + i, &format!("\n\n다른 이야기 {i}번."));
        }
        let st = s.record(&[], Some(clock(1_000))).unwrap();
        let pv = st.predictions.unwrap();
        assert_eq!((pv.hits, pv.missed), (0, 1));
        assert!(!pv.recent[0].hit);
        assert_eq!(pv.recent[0].cards, 1);
        assert_eq!(
            ids(st.cards.unwrap()),
            ["c0", "c1"],
            "빗나간 예측의 카드는 새것이어도 맨 아래"
        );
        assert_eq!(s.gathered_count().unwrap(), 1, "새로 모은 카드는 아니다");
        s.set_card_off("c1", true, 2_000).unwrap();
        assert_eq!(s.predictions_view().unwrap().recent[0].cards, 0);
        assert_eq!(s.store.event_count(kind::PREDICTION_MISSED).unwrap(), 1);
    }

    #[test]
    fn ai_written_paragraphs_do_not_count_as_a_hit() {
        let mut s = session("서론이다.");
        s.add_predictions(
            &gathered(vec![next("위치 인코딩", &["위치", "인코딩"])]),
            "m",
            "",
            1,
        )
        .unwrap();
        let end = s.tracker.doc().encode_utf16().count();
        let mut e = crate::session::tests::edit(
            5,
            end,
            "",
            "\n\n위치 인코딩을 붙여 넣었다.",
            yeobaek_core::edit::Via::Paste,
        );
        e.make = None;
        s.record(&[e], Some(clock(100))).unwrap();
        assert_eq!(s.predictions_view().unwrap().open.len(), 1);
    }
}
