//! 써줘: 부르면 쓴다. 먼저 써주지 않는다.
//!
//! 흐름: 빈 줄에서 Space, Mod-J, 선택 위 "AI" 버튼으로 칸이 열린다 → 자연어로 요청 →
//! [`Session::begin_make`](잠금 안: 묶음과 make 이벤트) → 두뇌(잠금 밖) → [`Session::finish_make`](made 이벤트, 미리보기).
//! 미리보기는 본문 밖(칸 안)에만 있다. 넣기를 누르면 화면이 `AiWrite`/`AiEdit` 편집으로 넣고,
//! [`Session::record`]가 미리보기와 글자 하나까지 같은지 확인한 뒤 작성 출처에 AI 구간으로 남긴다.
//!
//! 찾아 쓰기(`research`): 두뇌가 웹을 찾아 [n]을 단다. 자동 수집과 같은 두 겹 확인을 지난 출처만 남고(본문 끝 목록),
//! 나머지 번호는 `[확인 필요]`가 된다. 남은 출처는 "모은 것"에 근거 카드로도 쌓는다(넣지 않아도 자료는 남는다).
//!
//! 맥락은 대화와 같은 규칙이다(보이는 것이 맥락이다). 선택한 글은 고칠 대상이라 뺄 수 없다.

use serde::Serialize;
use serde_json::json;
use yeobaek_brain::proxy::Routed;
use yeobaek_brain::{BrainError, Made, MakeRequest, Previous, SourceDraft};
use yeobaek_core::card::{CardKind, Source};
use yeobaek_store::kind;

use crate::session::{Clock, NewCard, Session, err};
use crate::talk::{ContextItem, byte_of_utf16};

/// 화면이 보낸 써줘 요청 하나
#[derive(Debug, Default, Clone)]
pub struct MakeAsk {
    pub instruction: String,
    /// 쓸 자리(편집기 위치, UTF-16). 고칠 때는 없음
    pub cursor: Option<usize>,
    /// 고칠 글 [from, to)
    pub selection: Option<[usize; 2]>,
    /// 이어서 고칠 앞 미리보기의 요청 번호
    pub previous: Option<i64>,
    /// 칩에서 뺀 맥락 항목
    pub exclude: Vec<String>,
    /// 웹에서 찾아 쓰고 확인한 출처를 단다
    pub research: bool,
}

/// 두뇌로 보낼 써줘 요청. `begin_make`가 만들고 `finish_make`가 마무리한다
#[derive(Debug, Clone)]
pub struct Making {
    /// make 이벤트 번호(요청 번호). 넣을 때 편집에 실려 온다
    pub id: i64,
    pub at: u64,
    pub req: MakeRequest,
}

/// 칸에 띄울 미리보기
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Preview {
    /// 요청 번호. 넣기, 이어서 고치기에 쓴다
    pub id: i64,
    pub text: Option<String>,
    pub error: Option<String>,
    pub model: Option<String>,
    /// 찾아 쓰기에서 확인을 통과한 출처(본문 끝 목록과 같은 순서). "모은 것"에도 카드로 쌓인다
    pub sources: Vec<Source>,
    /// 확인하지 못해 뺀 출처 수. 그 번호는 본문에서 `[확인 필요]`가 된다
    pub dropped: usize,
}

/// 편집기 위치(UTF-16) [a, b)의 글. 범위가 틀리면 `None`
fn slice16(doc: &str, [a, b]: [usize; 2]) -> Option<&str> {
    if a > b || b > doc.encode_utf16().count() {
        return None;
    }
    doc.get(byte_of_utf16(doc, a)..byte_of_utf16(doc, b))
}

impl Session {
    /// 칸 아래 맥락 항목. 대화 항목에, 글을 골랐으면 "선택한 글"(뺄 수 없음)을 더한다
    pub fn write_context(
        &self,
        cursor: Option<usize>,
        selection: Option<[usize; 2]>,
        clock: Clock,
    ) -> Result<Vec<ContextItem>, String> {
        Ok(self
            .make_items(cursor, selection, clock)?
            .into_iter()
            .map(|(i, _)| i)
            .collect())
    }

    fn make_items(
        &self,
        cursor: Option<usize>,
        selection: Option<[usize; 2]>,
        clock: Clock,
    ) -> Result<Vec<(ContextItem, Option<yeobaek_brain::ContextPart>)>, String> {
        let mut items = self.context(cursor.or(selection.map(|[a, _]| a)), clock)?;
        if let Some(sel) = selection {
            let text = slice16(self.tracker.doc(), sel).ok_or("선택한 곳이 본문 밖입니다")?;
            let fixed = items.iter().take_while(|(i, _)| i.fixed).count();
            let item = ContextItem {
                key: "selection",
                label: format!("선택한 글 {}자", text.chars().count()),
                fixed: true,
                ranges: vec![sel],
            };
            items.insert(fixed, (item, None));
        }
        Ok(items)
    }

    /// 요청을 만들고 make 이벤트를 남긴다. `previous`가 있으면 그 미리보기를 이어서 고친다
    pub fn begin_make(&mut self, ask: &MakeAsk, clock: Clock) -> Result<Making, String> {
        let MakeAsk {
            cursor,
            selection,
            previous,
            research,
            ..
        } = *ask;
        let exclude = &ask.exclude;
        let instruction = ask.instruction.trim();
        if instruction.is_empty() {
            return Err("무엇을 쓸지 적어 주세요".into());
        }
        let target = match selection {
            Some(sel) => {
                let t = slice16(self.tracker.doc(), sel).ok_or("선택한 곳이 본문 밖입니다")?;
                if t.trim().is_empty() {
                    return Err("고칠 글을 선택해 주세요".into());
                }
                Some(t.to_string())
            }
            None => None,
        };
        let prev = match previous {
            Some(id) => Some(Previous {
                instruction: self.make_instruction(id)?.unwrap_or_default(),
                text: self
                    .preview_text(id)
                    .ok_or("앞 미리보기를 찾지 못했습니다")?,
            }),
            None => None,
        };
        let mut req = MakeRequest {
            instruction: instruction.to_string(),
            purpose: self.purpose.raw.clone(),
            pins: self.store.pins().map_err(err)?,
            target,
            previous: prev,
            research,
            ..Default::default()
        };
        let mut used = Vec::new();
        for (item, part) in self.make_items(cursor, selection, clock)? {
            if item.fixed || !exclude.iter().any(|e| e == item.key) {
                used.push(item.key);
                req.context.extend(part);
            }
        }
        if research && used.contains(&"cards") {
            let sources = self.context_cards()?.into_iter().flat_map(|c| c.sources);
            req.known = sources
                .filter(|s| crate::cite::web(&s.locator))
                .filter_map(|s| {
                    Some(SourceDraft {
                        title: s.title,
                        url: s.locator,
                        quote: s.quote.filter(|q| !q.trim().is_empty())?,
                    })
                })
                .collect();
        }
        let data = json!({
            "instruction": instruction,
            "context": used,
            "selection": selection,
            "previous": previous,
            "research": research,
        });
        let id = self
            .store
            .append_event(clock.now_ms, kind::MAKE, &data.to_string())
            .map_err(err)?;
        Ok(Making {
            id,
            at: clock.now_ms,
            req,
        })
    }

    /// 답을 기록한다(made, 사용량). 미리보기를 돌려준다
    pub fn finish_make(
        &mut self,
        m: &Making,
        result: &Result<Routed<Made>, BrainError>,
        day: &str,
        at_ms: u64,
    ) -> Result<Preview, String> {
        match result {
            Err(e) => {
                let data = json!({ "make": m.id, "error": e.to_string() });
                self.store
                    .append_event(at_ms, kind::MADE, &data.to_string())
                    .map_err(err)?;
                Ok(Preview {
                    id: m.id,
                    text: None,
                    error: Some(e.to_string()),
                    model: None,
                    sources: vec![],
                    dropped: 0,
                })
            }
            Ok(r) => {
                let who = format!("{}/{}", r.brain, r.model);
                let text = r.answer.text.clone();
                let made = &r.answer;
                let data = json!({
                    "make": m.id, "model": who, "text": text,
                    "sources": made.sources, "failures": made.failures,
                });
                self.store
                    .append_event(at_ms, kind::MADE, &data.to_string())
                    .map_err(err)?;
                let sources: Vec<Source> = made
                    .sources
                    .iter()
                    .map(|s| Source {
                        title: s.title.clone(),
                        locator: s.url.clone(),
                        quote: Some(s.quote.clone()),
                    })
                    .collect();
                self.add_found(m, &who, &sources, at_ms)?;
                self.count_usage(day, r, &r.answer.usage);
                self.previews.insert(m.id, text.clone());
                Ok(Preview {
                    id: m.id,
                    text: Some(text),
                    error: None,
                    model: Some(who),
                    dropped: made.failures.len(),
                    sources,
                })
            }
        }
    }

    /// 찾아 쓰며 확인한 출처를 "모은 것"에 카드로 쌓는다(넣지 않아도 자료는 남는다). 이미 모은 주소는 건너뛴다
    fn add_found(
        &mut self,
        m: &Making,
        who: &str,
        sources: &[Source],
        at_ms: u64,
    ) -> Result<(), String> {
        let mut known = self.store.card_locators().map_err(err)?;
        let mut rows: Vec<(u64, &str, String)> = Vec::new();
        for s in sources {
            if known.contains(&s.locator) {
                continue;
            }
            known.push(s.locator.clone());
            let id = self.add_card(
                NewCard {
                    seed: format!("make:{}:{}", m.id, s.locator),
                    kind: CardKind::Evidence,
                    about: s.title.clone(),
                    summary: format!("\"{}\"를 찾아 쓰며 확인한 자료입니다.", m.req.instruction),
                    sources: std::slice::from_ref(s),
                    keywords: &[],
                    anchor: "",
                    reason: &json!({ "via": "make", "make": m.id }),
                },
                at_ms,
            )?;
            rows.push((
                at_ms,
                kind::CARD_ADDED,
                json!({ "id": id, "model": who, "make": m.id }).to_string(),
            ));
        }
        self.store.append_events(rows).map_err(err)?;
        Ok(())
    }

    /// 그 요청의 글(make 이벤트의 instruction)
    fn make_instruction(&self, id: i64) -> Result<Option<String>, String> {
        let Some(row) = self.store.event(id).map_err(err)? else {
            return Ok(None);
        };
        if row.kind != kind::MAKE {
            return Ok(None);
        }
        let v: serde_json::Value = serde_json::from_str(&row.data).unwrap_or_default();
        Ok(v["instruction"].as_str().map(String::from))
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use yeobaek_brain::SourceCheck;
    use yeobaek_brain::proxy::{Models, NoUsage, Proxy, Role};
    use yeobaek_core::edit::{Edit, Via};
    use yeobaek_core::provenance::Origin;

    use super::*;
    use crate::session::now_ms;

    const DOC: &str = "긴 문맥에서 모델은 가운데 정보를 잘 쓰지 못한다.\n\n이 글은 그 원인을 위치 인코딩에서 찾는다.";

    fn temp_doc(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("yeobaek-write-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("본문.txt");
        std::fs::write(&path, DOC).unwrap();
        path
    }

    fn clock(now_ms: u64) -> Clock {
        Clock {
            now_ms,
            day_start_ms: 0,
        }
    }

    /// 출처 확인을 언제나 통과시키는 시험용 검사(링크를 실제로 열지 않는다)
    struct Pass;
    impl SourceCheck for Pass {
        fn check(&self, _url: &str, _quote: &str) -> Result<(), String> {
            Ok(())
        }
    }

    fn make(
        s: &mut Session,
        instruction: &str,
        selection: Option<[usize; 2]>,
        previous: Option<i64>,
    ) -> Preview {
        make_with(s, instruction, selection, previous, false)
    }

    fn make_with(
        s: &mut Session,
        instruction: &str,
        selection: Option<[usize; 2]>,
        previous: Option<i64>,
        research: bool,
    ) -> Preview {
        let m = Models {
            make: "mock/echo".into(),
            ..Models::default()
        };
        let mut p = Proxy::connect_role(&m, Role::Make).unwrap();
        let at = now_ms();
        let mk = s
            .begin_make(
                &MakeAsk {
                    instruction: instruction.into(),
                    selection,
                    previous,
                    research,
                    ..MakeAsk::default()
                },
                clock(at),
            )
            .unwrap();
        let r = p.make(&mk.req, &Pass, &mut NoUsage);
        s.finish_make(&mk, &r, "2026-12-19", at + 1).unwrap()
    }

    /// 찾아 쓰기에는 맥락으로 보낸 카드의 자료를 확인할 구절과 함께 넘긴다. 카드를 빼면 넘기지 않는다
    #[test]
    fn research_make_may_cite_the_cards_it_sent() {
        let path = temp_doc("cards");
        let (mut s, _) = Session::open(&path).unwrap();
        for (id, status, url) in [
            ("a", "new", "https://a.kr/1"),
            ("b", "bad", "https://b.kr/2"),
            ("f", "new", "/서재/책.pdf"),
        ] {
            s.store()
                .add_card(&yeobaek_store::CardRow {
                    id: id.into(),
                    kind: "evidence".into(),
                    status: status.into(),
                    sources: format!(r#"[{{"title":"숲","locator":"{url}","quote":"구절"}}]"#),
                    trigger_reason: "{}".into(),
                    ..Default::default()
                })
                .unwrap();
        }
        let mut known = |research, exclude: &[&str]| {
            let ask = MakeAsk {
                instruction: "근거".into(),
                research,
                exclude: exclude.iter().map(|e| e.to_string()).collect(),
                ..MakeAsk::default()
            };
            let req = s.begin_make(&ask, clock(now_ms())).unwrap().req;
            req.known.into_iter().map(|k| k.url).collect::<Vec<_>>()
        };
        assert_eq!(known(true, &[]), ["https://a.kr/1"]);
        assert!(known(true, &["cards"]).is_empty());
        assert!(known(false, &[]).is_empty());
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    /// 찾아 쓰기: 확인한 출처만 [n]과 목록으로 남고, 모은 것에 카드로 쌓이며, 같은 자료는 두 번 쌓이지 않는다
    #[test]
    fn research_make_cites_checked_sources_and_collects_them() {
        let path = temp_doc("research");
        let (mut s, _) = Session::open(&path).unwrap();
        let p = make_with(&mut s, "근거를 찾아 써줘", None, None, true);
        let text = p.text.clone().unwrap();
        assert!(text.contains("[1]"), "{text}");
        assert!(
            text.contains("[확인 필요]"),
            "검색에 없던 출처는 번호를 잃는다: {text}"
        );
        assert_eq!(p.sources.len(), 1);
        assert_eq!(p.dropped, 1);
        assert!(text.ends_with(&format!(
            "[1] {}, {}",
            p.sources[0].title, p.sources[0].locator
        )));
        assert_eq!(s.tracker.doc(), DOC, "미리보기는 본문 밖");
        let cards = s.store().cards().unwrap();
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].kind, "evidence");
        assert!(cards[0].trigger_reason.contains("\"make\""));
        assert_eq!(s.store().event_count(kind::CARD_ADDED).unwrap(), 1);
        let made = s
            .store()
            .event_by(kind::MADE, "make", p.id)
            .unwrap()
            .unwrap();
        assert!(made.data.contains("failures"), "{}", made.data);

        let again = make_with(&mut s, "근거를 찾아 써줘", None, None, true);
        assert_eq!(again.sources.len(), 1);
        assert_eq!(
            s.store().cards().unwrap().len(),
            1,
            "같은 자료는 한 번만 모은다"
        );

        // 넣으면 AI 구간이 된다
        let end = u16len(DOC);
        s.record(
            &[edit(
                end,
                "",
                &format!("\n\n{text}"),
                Via::AiWrite,
                Some(p.id),
            )],
            Some(clock(now_ms())),
        )
        .unwrap();
        assert_eq!(origins(&s), [Origin::Unknown, Origin::AiWrite]);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    fn edit(pos: usize, del: &str, ins: &str, via: Via, make: Option<i64>) -> Edit {
        Edit {
            at_ms: now_ms(),
            pos,
            deleted: del.into(),
            inserted: ins.into(),
            via,
            make,
        }
    }

    fn u16len(s: &str) -> usize {
        s.encode_utf16().count()
    }

    /// 모든 구간에 출처가 있다: 구간이 본문 처음부터 끝까지 빈틈없이 덮는다
    fn assert_covers(s: &Session) {
        let spans = s.prov.spans();
        let mut at = 0;
        for sp in &spans {
            assert_eq!(sp.start, at, "빈틈: {spans:?}");
            at = sp.end;
        }
        assert_eq!(at, u16len(s.tracker.doc()));
    }

    fn origins(s: &Session) -> Vec<Origin> {
        s.prov.spans().iter().map(|s| s.origin).collect()
    }

    /// 8단계 기준: 넣기 없이 AI 글이 본문에 들어가지 않고, 넣은 구간은 AI로 남고 신호에서 빠진다
    #[test]
    fn preview_stays_out_until_inserted_and_inserted_text_is_ai() {
        let path = temp_doc("insert");
        let (mut s, _) = Session::open(&path).unwrap();
        let p = make(&mut s, "다음 문단을 써줘", None, None);
        let text = p.text.clone().unwrap();
        assert_eq!(s.tracker.doc(), DOC, "미리보기는 본문에 들어가지 않는다");
        assert_eq!(s.store().event_count(kind::MAKE).unwrap(), 1);
        assert_eq!(s.store().event_count(kind::MADE).unwrap(), 1);
        assert_eq!(s.store().usage_on("2026-12-19").unwrap()[0].2.input, 10);

        // 넣기: 문단으로(빈 줄 + 글). 문단 완성 신호가 나오지 않는다
        let end = u16len(DOC);
        let inserted = format!("\n\n{text}");
        let st = s
            .record(
                &[edit(end, "", &inserted, Via::AiWrite, Some(p.id))],
                Some(clock(now_ms())),
            )
            .unwrap();
        assert_eq!(st.signals, 0, "AI 글은 신호가 아니다");
        assert_eq!(origins(&s), [Origin::Unknown, Origin::AiWrite]);
        assert_eq!(s.prov.spans()[1].make, Some(p.id));
        assert_eq!(s.store().event_count(kind::AI_INSERT).unwrap(), 1);
        assert_eq!(s.store().event_count(kind::PARAGRAPH_DONE).unwrap(), 0);
        assert!(
            !s.human_doc().contains("시험 두뇌"),
            "신호용 본문에서 AI 글은 가려진다"
        );
        let now = s.now(clock(now_ms())).unwrap();
        assert!(
            !now.focus.iter().any(|w| w.contains("두뇌")),
            "초점은 사람 글에서: {:?}",
            now.focus
        );
        assert_covers(&s);

        // AI 글을 지우는 것은 망설임이 아니다
        let ai_start = end + 2;
        let gone = "시험 두뇌가 쓴 문단입니다.";
        let st = s
            .record(
                &[edit(ai_start, gone, "", Via::Delete, None)],
                Some(clock(now_ms() + 5_000)),
            )
            .unwrap();
        assert_eq!(st.signals, 0);
        assert!(s.tracker.hesitations().is_empty());
        assert_covers(&s);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn insert_that_does_not_match_the_preview_is_unknown() {
        let path = temp_doc("mismatch");
        let (mut s, _) = Session::open(&path).unwrap();
        let p = make(&mut s, "써줘", None, None);
        let end = u16len(DOC);
        // 미리보기와 다른 글, 없는 요청 번호, 번호 없음
        s.record(&[edit(end, "", " 다른 글", Via::AiWrite, Some(p.id))], None)
            .unwrap();
        s.record(&[edit(0, "", "x", Via::AiWrite, Some(9999))], None)
            .unwrap();
        s.record(&[edit(0, "", "y", Via::AiWrite, None)], None)
            .unwrap();
        assert_eq!(s.store().event_count(kind::AI_UNVERIFIED).unwrap(), 3);
        assert_eq!(s.store().event_count(kind::AI_INSERT).unwrap(), 0);
        assert!(origins(&s).iter().all(|o| *o == Origin::Unknown));
        assert_covers(&s);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn selection_is_rewritten_as_ai_edit_and_can_be_refined() {
        let path = temp_doc("edit");
        let (mut s, _) = Session::open(&path).unwrap();
        let sel = [
            0,
            u16len("긴 문맥에서 모델은 가운데 정보를 잘 쓰지 못한다."),
        ];
        let items = s.write_context(None, Some(sel), clock(now_ms())).unwrap();
        let chip = items.iter().find(|i| i.key == "selection").unwrap();
        assert!(chip.fixed && chip.ranges == [sel]);

        let p1 = make(&mut s, "다듬어", Some(sel), None);
        assert!(p1.text.as_deref().unwrap().starts_with("긴 문맥에서"));
        // 이어서 고치기: 앞 미리보기를 고친다
        let p2 = make(&mut s, "더 짧게", Some(sel), Some(p1.id));
        let t2 = p2.text.clone().unwrap();
        assert!(
            t2.starts_with(p1.text.as_deref().unwrap()) && t2.ends_with("(더 짧게에 맞춰 고침)")
        );

        let old = "긴 문맥에서 모델은 가운데 정보를 잘 쓰지 못한다.";
        s.record(&[edit(0, old, &t2, Via::AiEdit, Some(p2.id))], None)
            .unwrap();
        assert_eq!(origins(&s)[0], Origin::AiEdit);
        assert_eq!(s.store().event_count(kind::AI_REPLACE).unwrap(), 1);
        assert_covers(&s);

        assert!(
            s.begin_make(
                &MakeAsk {
                    instruction: "다듬어".into(),
                    selection: Some([0, 99999]),
                    ..MakeAsk::default()
                },
                clock(1)
            )
            .is_err()
        );
        assert!(
            s.begin_make(
                &MakeAsk {
                    instruction: "  ".into(),
                    ..MakeAsk::default()
                },
                clock(1)
            )
            .is_err()
        );
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn provenance_survives_save_reopen_and_outside_edits() {
        let path = temp_doc("reopen");
        let (mut s, _) = Session::open(&path).unwrap();
        let p = make(&mut s, "써줘", None, None);
        let text = p.text.clone().unwrap();
        s.record(&[edit(0, "", &text, Via::AiWrite, Some(p.id))], None)
            .unwrap();
        s.record(&[edit(0, "", "내 글. ", Via::Type, None)], None)
            .unwrap();
        let doc = s.tracker.doc().to_string();
        s.save(&doc, now_ms()).unwrap();
        let before = s.prov.spans();
        s.end_session(now_ms()).unwrap();
        drop(s);

        let (s, _) = Session::open(&path).unwrap();
        assert_eq!(s.prov.spans(), before, "다시 열어도 같은 출처");
        // 미리보기는 기록에서 찾는다(고쳐 쓰기 판단에 쓴다)
        assert_eq!(s.preview_text(p.id).as_deref(), Some(text.as_str()));
        drop(s);

        // 앱 밖에서 끝에 한 줄을 더하면 앞쪽 출처는 그대로, 바뀐 곳만 모름
        std::fs::write(&path, format!("{doc}\n밖에서 더함")).unwrap();
        let (s, _) = Session::open(&path).unwrap();
        let o = origins(&s);
        assert_eq!(&o[..2], [Origin::Human, Origin::AiWrite]);
        assert_eq!(o.last(), Some(&Origin::Unknown));
        assert_covers(&s);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn rewriting_ai_text_makes_it_human_when_idle() {
        let path = temp_doc("rewrite");
        let (mut s, _) = Session::open(&path).unwrap();
        let p = make(&mut s, "써줘", None, None);
        let text = p.text.clone().unwrap();
        s.record(&[edit(0, "", &text, Via::AiWrite, Some(p.id))], None)
            .unwrap();
        // 사람이 AI 글을 거의 다 바꿔 씀(지우고 새로 침)
        let mine = "위치 인코딩이 앞부분을 흐리게 만든다고 나는 본다.";
        s.record(
            &[edit(0, &text, mine, Via::Type, None)],
            Some(clock(now_ms())),
        )
        .unwrap();
        assert!(!origins(&s).contains(&Origin::AiWrite));
        // 일부만 남기고 고쳐 쓴 경우: 남은 AI 조각과 원래 글을 비교해 사람 구간이 된다
        let p = make(&mut s, "또 써줘", None, None);
        let t = p.text.clone().unwrap();
        let end = u16len(s.tracker.doc());
        s.record(&[edit(end, "", &t, Via::AiWrite, Some(p.id))], None)
            .unwrap();
        let keep = "시험";
        let rest = &t[keep.len()..];
        s.record(
            &[edit(
                end + u16len(keep),
                rest,
                " 결과로 보면 가운데 정보 손실은 줄어든다.",
                Via::Type,
                None,
            )],
            Some(clock(now_ms())),
        )
        .unwrap();
        assert!(
            !origins(&s).contains(&Origin::AiWrite),
            "{:?}",
            s.prov.spans()
        );
        assert_eq!(s.store().event_count(kind::AI_REWRITTEN).unwrap(), 1);
        assert_covers(&s);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
