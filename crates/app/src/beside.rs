//! 같이 쓰기: 글쓴이가 쓰는 동안 AI가 옆 칸에서 같은 주제로 자기 글을 이어 쓴다.
//!
//! - 켰을 때만 돈다. 추천과 달리 멈추기를 기다리지 않는다: 글이 [`NEW_CHARS`]만큼 달라질 때마다 한 문단씩([`Session::take_beside`]).
//! - 저절로 도는 일이라 자동 수집 두뇌와 그 하루 한도로 부른다. 가져온 지난 대화는 보내지 않는다.
//! - 쓰는 중인 글은 화면으로만 흘려보낸다(`beside_live`). 다 쓰고 확인을 지난 글만 `beside_text` 이벤트에 남는다.
//! - 본문은 바뀌지 않는다. 문단마다 써줘의 미리보기처럼 요청 번호를 받고, 사용자가 넣기를 누르면 그 번호로 들어간다.
//! - "새로 쓰기"는 `beside_clear`를 남긴다. 그 앞의 글은 보이지 않고 두뇌에도 가지 않는다(기록은 지우지 않는다).

use std::collections::HashSet;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::json;
use yeobaek_brain::BrainError;
use yeobaek_brain::beside::{Beside, BesideRequest, MINE};
use yeobaek_brain::proxy::Routed;
use yeobaek_brain::suggest::{Material, MaterialKind, SuggestRequest};
use yeobaek_store::kind;

use crate::place;
use crate::session::{Clock, Session, err};
use crate::suggest::{BASIS_CHARS, FULL_CHARS, cut};

/// 이만큼은 써야 주제와 말투를 안다
pub const MIN_CHARS: usize = 40;
/// 지난번 뒤로 사람이 쓴 글이 이만큼 달라지면 한 문단을 잇는다
pub const NEW_CHARS: usize = 80;
/// 아무리 빨리 써도 이만큼은 사이를 둔다
pub const GAP_MS: u64 = 15_000;
/// 한 번에 쓰는 길이. 글쓴이가 그사이 쓴 만큼을 이 사이로
const LENGTH: std::ops::RangeInclusive<usize> = 120..=350;
/// 보여 주는 문단의 수
const SHOWN: usize = 40;

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct BesideView {
    pub on: bool,
    /// AI가 쓴 문단, 오래된 것부터
    pub turns: Vec<TurnView>,
    /// 아직 쓰지 않는 까닭
    pub short: Option<String>,
    /// 지금 쓰는 중이다(앱이 채운다)
    pub running: bool,
    /// 켜 두었는데 쉬는 까닭(앱이 채운다)
    pub resting: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TurnView {
    /// 넣을 때 편집에 실어 보낼 요청 번호
    pub make: i64,
    pub text: String,
    /// 넣을 자리: 쓸 때 글쓴이가 머물던 문단(UTF-16 [from, to)) 바로 뒤. 없어졌으면 없음
    pub after: Option<[usize; 2]>,
    pub tail: String,
    /// 지금 본문에 있다
    pub placed: bool,
}

#[derive(Debug, Clone)]
pub struct PendingBeside {
    pub path: PathBuf,
    /// beside 이벤트 번호
    pub id: i64,
    pub req: BesideRequest,
    chars: usize,
}

/// beside_text 이벤트
#[derive(Serialize, Deserialize)]
struct Turn {
    beside: i64,
    brain: String,
    model: String,
    /// 부를 때 사람이 쓴 글자 수
    chars: usize,
    make: i64,
    text: String,
    after: Option<Material>,
}

impl Session {
    /// 새로 쓰기 뒤의 문단, 오래된 것부터
    fn beside_turns(&self) -> Result<Vec<Turn>, String> {
        let kinds = [kind::BESIDE_TEXT, kind::BESIDE_CLEAR];
        let mut out = Vec::new();
        for e in self.store.recent_events(&kinds, SHOWN).map_err(err)? {
            if e.kind == kind::BESIDE_CLEAR {
                out.clear();
            } else if let Ok(t) = serde_json::from_str(&e.data) {
                out.push(t);
            }
        }
        Ok(out)
    }

    /// 편집을 받을 때마다 부른다(멈추지 않아도). 때가 되었으면 묶음을 만든다. `hold`가 있으면 보내지 않는다
    pub fn take_beside(
        &mut self,
        clock: Clock,
        hold: Option<String>,
    ) -> Result<Option<PendingBeside>, String> {
        let early = |(at, _): &(u64, usize)| clock.now_ms.saturating_sub(*at) < GAP_MS;
        if !self.beside
            || hold.is_some()
            || self.is_out_of_sync()
            || self.last_beside.as_ref().is_some_and(early)
        {
            return Ok(None);
        }
        let chars = self.human_chars();
        if chars < MIN_CHARS {
            return Ok(None);
        }
        let turns = self.beside_turns()?;
        // 실패한 부름도 센다: 같은 글로 되풀이해 부르지 않는다
        let last = self.last_beside.map(|l| l.1);
        let last = last.or(turns.last().map(|t| t.chars));
        let grown = last.map_or(chars, |l| chars.abs_diff(l));
        if last.is_some() && grown < NEW_CHARS {
            return Ok(None);
        }
        let pieces = place::pieces(self.tracker.doc(), FULL_CHARS);
        let materials = self.materials(&pieces, None, true)?;
        let note = json!({ "materials": materials.len() }).to_string();
        let id = self
            .store
            .append_event(clock.now_ms, kind::BESIDE, &note)
            .map_err(err)?;
        self.last_beside = Some((clock.now_ms, chars));
        let skip = turns.len().saturating_sub(MINE);
        Ok(Some(PendingBeside {
            path: self.path().to_path_buf(),
            id,
            req: BesideRequest {
                base: SuggestRequest {
                    materials,
                    draft: self.tracker.doc().to_string(),
                    ..Default::default()
                },
                mine: turns.into_iter().skip(skip).map(|t| t.text).collect(),
                chars: grown.clamp(*LENGTH.start(), *LENGTH.end()),
            },
            chars,
        }))
    }

    /// 답을 기록한다. 실패도 남긴다. 기다리는 사이 "새로 쓰기"를 눌렀으면 버린다
    pub fn finish_beside(
        &mut self,
        p: &PendingBeside,
        result: &Result<Routed<Beside>, BrainError>,
        at_ms: u64,
    ) -> Result<usize, String> {
        let r = match result {
            Ok(r) => r,
            Err(e) => {
                let data = json!({ "beside": p.id, "why": e.to_string() }).to_string();
                self.store
                    .append_event(at_ms, kind::BESIDE_FAILED, &data)
                    .map_err(err)?;
                return Ok(0);
            }
        };
        let cleared = self
            .store
            .recent_events(&[kind::BESIDE_CLEAR], 1)
            .map_err(err)?;
        if cleared.last().is_some_and(|e| e.id > p.id) {
            return Ok(0);
        }
        let who = format!("{}/{}", r.brain, r.model);
        let asked = json!({ "instruction": "같이 쓰기", "beside": p.id });
        let make = self.keep_text(&asked, &who, &r.answer.text, at_ms)?;
        let here = |m: &&Material| m.kind == MaterialKind::Here;
        let after = p.req.base.materials.iter().find(here).cloned();
        let turn = Turn {
            beside: p.id,
            brain: r.brain.clone(),
            model: r.model.clone(),
            chars: p.chars,
            make,
            text: r.answer.text.clone(),
            after: after.map(|m| Material {
                text: cut(&m.text, BASIS_CHARS),
                ..m
            }),
        };
        let data = serde_json::to_string(&turn).map_err(|e| e.to_string())?;
        self.store
            .append_event(at_ms, kind::BESIDE_TEXT, &data)
            .map_err(err)?;
        Ok(1)
    }

    /// 새로 쓰기: 지금까지의 것을 치우고 첫머리부터. 다음 부름은 기다리지 않는다
    pub fn clear_beside(&mut self, at_ms: u64) -> Result<(), String> {
        self.store
            .append_event(at_ms, kind::BESIDE_CLEAR, "{}")
            .map_err(err)?;
        self.last_beside = None;
        Ok(())
    }

    pub fn beside_view(&self) -> Result<BesideView, String> {
        let doc = self.tracker.doc();
        let pieces = place::pieces(doc, FULL_CHARS);
        let makes: HashSet<i64> = self.prov.makes_by_line(doc).iter().map(|m| m.1).collect();
        let turn = |t: Turn| {
            let after = t.after.and_then(|a| place::find_end(&pieces, &a));
            let after = after.map(|i| &pieces[i]);
            TurnView {
                make: t.make,
                placed: makes.contains(&t.make),
                text: t.text,
                after: after.map(|p| p.range),
                tail: after.map(|p| place::tail(&p.line)).unwrap_or_default(),
            }
        };
        Ok(BesideView {
            on: self.beside,
            turns: self.beside_turns()?.into_iter().map(turn).collect(),
            short: (self.human_chars() < MIN_CHARS)
                .then(|| format!("{MIN_CHARS}자쯤 쓰면 AI도 같은 주제로 쓰기 시작합니다.")),
            ..Default::default()
        })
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
        그해 여름 골목은 유난히 더웠다. 나무가 없어서 그랬을 것이다.";

    fn open(text: &str) -> Session {
        let store = Store::open_in_memory().unwrap();
        let mut s = Session::with_store(Path::new("/없음/본문.txt"), store, text, "");
        s.beside = true;
        s
    }

    fn at(now_ms: u64) -> Clock {
        Clock {
            now_ms,
            day_start_ms: 0,
        }
    }

    fn answer(p: &PendingBeside) -> Result<Routed<Beside>, BrainError> {
        let echo = || "mock/echo".to_string();
        Proxy::connect(&Models {
            chat: echo(),
            auto: echo(),
            make: echo(),
            photo: String::new(),
        })
        .unwrap()
        .beside(&p.req, &mut |_| (), &mut NoUsage)
    }

    /// 글 끝에 `text`를 친다. 멈추지 않는다
    fn types(s: &mut Session, text: &str, ts: u64) {
        let end = s.tracker.doc().encode_utf16().count();
        s.record(&[edit(ts, end, "", text, Via::Type)], None)
            .unwrap();
    }

    const MORE: &str = "\n\n구청은 뿌리가 보도블록을 들어 올려서 어쩔 수 없었다고 했다. 다른 방법은 없었을까 오래 생각했다. 전화를 끊고 나서도 나는 한참을 그 앞에 서 있었고 해가 졌다.";

    #[test]
    fn writes_a_paragraph_each_time_the_writer_has_written_enough() {
        let mut s = open(BODY);
        s.beside = false;
        assert!(s.take_beside(at(1), None).unwrap().is_none(), "꺼져 있다");
        s.beside = true;
        let held = s.take_beside(at(1), Some("over_budget".into())).unwrap();
        assert!(held.is_none(), "하루 한도");
        let p = s.take_beside(at(1), None).unwrap().expect("켜면 바로");
        assert!(p.req.mine.is_empty());
        assert_eq!(s.finish_beside(&p, &answer(&p), 2).unwrap(), 1);

        assert!(s.take_beside(at(GAP_MS + 5), None).unwrap().is_none());
        types(&mut s, MORE, 10);
        assert!(s.take_beside(at(100), None).unwrap().is_none(), "이르다");
        // 멈추지 않아도(idle 없이) 잇는다. 앞에 쓴 글을 함께 보내고, 지금 머무는 문단은 방금 쓴 것이다
        let p = s.take_beside(at(GAP_MS + 5), None).unwrap().unwrap();
        assert_eq!(p.req.mine.len(), 1);
        assert!(LENGTH.contains(&p.req.chars));
        let here = |m: &&Material| m.kind == MaterialKind::Here;
        let here = p.req.base.materials.iter().find(here).unwrap();
        assert!(here.text.starts_with("구청은"));
        s.finish_beside(&p, &answer(&p), GAP_MS + 9).unwrap();
        assert_eq!(s.beside_view().unwrap().turns.len(), 2);
    }

    #[test]
    fn failure_is_not_repeated_for_the_same_text() {
        let mut s = open(BODY);
        let p = s.take_beside(at(1), None).unwrap().unwrap();
        let failed = s.finish_beside(&p, &Err(BrainError::Refused), 2);
        assert_eq!(failed.unwrap(), 0);
        assert!(s.take_beside(at(GAP_MS * 9), None).unwrap().is_none());
        types(&mut s, MORE, 10);
        assert!(s.take_beside(at(GAP_MS * 9), None).unwrap().is_some());
    }

    #[test]
    fn the_draft_changes_only_when_inserted_and_it_counts_as_ai() {
        let mut s = open(BODY);
        let p = s.take_beside(at(1), None).unwrap().unwrap();
        s.finish_beside(&p, &answer(&p), 2).unwrap();
        assert_eq!(s.tracker.doc(), BODY);
        let human = s.human_chars();
        let t = s.beside_view().unwrap().turns.remove(0);
        assert!(!t.placed && t.tail.ends_with("그랬을 것이다."));
        let mut e = edit(
            9,
            t.after.unwrap()[1],
            "",
            &format!("\n\n{}", t.text),
            Via::AiWrite,
        );
        e.make = Some(t.make);
        s.record(&[e], Some(at(5_000))).unwrap();
        assert!(s.beside_view().unwrap().turns[0].placed);
        assert!(
            s.human_chars() < human + 5,
            "AI가 쓴 글은 내가 쓴 글이 아니다"
        );
        // 넣은 글 때문에 또 쓰지는 않는다
        assert!(s.take_beside(at(GAP_MS * 2), None).unwrap().is_none());
    }

    #[test]
    fn starting_over_forgets_the_old_text_and_the_answer_on_its_way() {
        let mut s = open(BODY);
        let p = s.take_beside(at(1), None).unwrap().unwrap();
        s.finish_beside(&p, &answer(&p), 2).unwrap();
        types(&mut s, MORE, 10);
        let late = s.take_beside(at(GAP_MS + 5), None).unwrap().unwrap();
        s.clear_beside(GAP_MS + 6).unwrap();
        assert_eq!(s.finish_beside(&late, &answer(&late), GAP_MS + 7), Ok(0));
        assert!(s.beside_view().unwrap().turns.is_empty());
        let p = s.take_beside(at(GAP_MS + 8), None).unwrap().expect("바로");
        assert!(p.req.mine.is_empty());
    }

    #[test]
    fn too_little_to_know_the_topic() {
        let mut s = open("짧다.");
        assert!(s.beside_view().unwrap().short.is_some());
        assert!(s.take_beside(at(1), None).unwrap().is_none());
    }
}
