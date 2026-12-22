//! 패널 대화와 세션 이어쓰기.
//!
//! **대화**: 맥락은 패널에 보이는 항목으로만 만든다(원칙 "보이는 것이 맥락이다").
//! 화면은 묻기 전에 [`Session::chat_view`]로 들어갈 항목을 받아 칸 아래에 보여주고, 사용자는 항목을 눌러 이번 요청에서 뺄 수 있다.
//! 목적과 고정한 결정은 늘 들어가고 뺄 수 없다(원문 그대로). 초안 전체는 두뇌로 가지 않고 차단 함수의 비교에만 쓴다.
//! 묻기는 둘로 나뉜다: [`Session::begin_ask`](잠금 안에서 묶음을 만들고 ask 이벤트) → 두뇌(잠금 밖) → [`Session::finish_ask`].
//! 대화는 events의 ask, answer로 남는다(터미널 `yeobaek ask -f`가 남긴 것도 같이 보인다).
//!
//! **세션 이어쓰기**: 글을 열면 세션이 열리고, 다른 글을 열거나 앱을 끄면 닫히며 압축된다.
//! 압축은 모델 없이 센다(쓴 글자, 완성한 문단, 모은 자료, 물은 것, 초점 낱말). 요약은 해석이라 숫자와 원문만 남긴다.
//! 목적과 고정한 결정은 압축하지 않는다. 다음 세션의 패널과 대화 맥락에 "지난 세션"으로 들어간다.

use serde::Serialize;
use serde_json::{Value, json};
use yeobaek_brain::proxy::Routed;
use yeobaek_brain::{AskRequest, BrainError, ContextPart};
use yeobaek_core::card::{CardKind, CardStatus};
use yeobaek_core::guard::{Item, ItemKind};
use yeobaek_core::keyword;
use yeobaek_core::text::{char_len, paragraphs};
use yeobaek_store::{SessionRow, UsageRow, kind};

use crate::session::{Clock, Session};

/// 맥락에 넣는 지난 대화 수
pub const HISTORY_TURNS: usize = 6;
/// 화면에 보여주는 지난 대화 수
pub const SHOWN_TURNS: usize = 30;
/// 맥락에 넣는 카드 수
pub const CONTEXT_CARDS: usize = 8;
/// 맥락 항목 하나의 최대 글자 수. 넘으면 앞에서부터 자른다(최근 것이 뒤에 있다)
pub const MAX_PART_CHARS: usize = 4_000;

/// 대화 한 번(물음과 답)
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Turn {
    /// ask 이벤트 번호
    pub id: i64,
    pub at: u64,
    pub question: String,
    /// 차단 함수를 지난 항목
    pub items: Vec<Item>,
    /// 막은 항목 수
    pub blocked: usize,
    pub error: Option<String>,
    pub model: Option<String>,
    /// 답이 아직 없다(물은 채로 앱이 꺼졌거나 지금 묻는 중)
    pub pending: bool,
}

/// 칸 아래 "맥락" 줄의 항목
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ContextItem {
    pub key: &'static str,
    pub label: String,
    /// 뺄 수 없다(목적, 고정한 결정)
    pub fixed: bool,
    /// 본문에서 이 항목이 가져가는 곳(편집기 위치, UTF-16 [from, to)). 화면이 본문 문단에 옅게 표시한다
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ranges: Vec<[usize; 2]>,
}

/// 지난 세션의 압축 결과
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Recap {
    pub started_at: u64,
    pub ended_at: u64,
    /// "412자 씀 · 문단 3개 완성 · 자료 2장 · 질문 2개"
    pub summary: String,
    /// 그 세션에서 물은 것(최근 셋)
    pub open_questions: Vec<String>,
    pub focus: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChatView {
    pub turns: Vec<Turn>,
    pub previous: Option<Recap>,
    pub context: Vec<ContextItem>,
}

/// 두뇌로 보낼 물음. `begin_ask`가 만들고 `finish_ask`가 마무리한다
#[derive(Debug, Clone)]
pub struct Asking {
    pub id: i64,
    pub at: u64,
    pub req: AskRequest,
}

fn err(e: yeobaek_store::Error) -> String {
    format!("기록하지 못했습니다: {e}")
}

impl Session {
    /// 대화창: 지난 대화, 지난 세션, 지금 들어갈 맥락 항목
    pub fn chat_view(&self, cursor: Option<usize>, clock: Clock) -> Result<ChatView, String> {
        Ok(ChatView {
            turns: self.turns(SHOWN_TURNS)?,
            previous: self.previous()?,
            context: self
                .context(cursor, clock)?
                .into_iter()
                .map(|(i, _)| i)
                .collect(),
        })
    }

    /// 묻기 시작: 맥락을 만들고(뺀 항목 제외) ask 이벤트를 남긴다
    pub fn begin_ask(
        &mut self,
        question: &str,
        cursor: Option<usize>,
        exclude: &[String],
        clock: Clock,
    ) -> Result<Asking, String> {
        let question = question.trim();
        if question.is_empty() {
            return Err("물을 것을 적어 주세요".into());
        }
        let mut req = AskRequest {
            question: question.to_string(),
            purpose: self.purpose.raw.clone(),
            pins: self.store.pins().map_err(err)?,
            draft: self.tracker.doc().to_string(),
            ..Default::default()
        };
        let mut used = Vec::new();
        for (item, part) in self.context(cursor, clock)? {
            if item.fixed {
                used.push(item.key);
            } else if !exclude.iter().any(|e| e == item.key) {
                used.push(item.key);
                if let Some(part) = part {
                    req.context.push(part);
                }
            }
        }
        let id = self
            .store
            .append_event(
                clock.now_ms,
                kind::ASK,
                &json!({ "question": question, "context": used }).to_string(),
            )
            .map_err(err)?;
        Ok(Asking {
            id,
            at: clock.now_ms,
            req,
        })
    }

    /// 답을 기록한다(answer, 막은 항목은 blocked, 사용량). 화면에 보일 대화 한 번을 돌려준다
    pub fn finish_ask(
        &mut self,
        a: &Asking,
        result: &Result<Routed, BrainError>,
        day: &str,
        at_ms: u64,
    ) -> Result<Turn, String> {
        let mut turn = Turn {
            id: a.id,
            at: a.at,
            question: a.req.question.clone(),
            items: vec![],
            blocked: 0,
            error: None,
            model: None,
            pending: false,
        };
        match result {
            Err(e) => {
                turn.error = Some(e.to_string());
                let data = json!({ "ask": a.id, "error": e.to_string() });
                self.store
                    .append_event(at_ms, kind::ANSWER, &data.to_string())
                    .map_err(err)?;
            }
            Ok(r) => {
                let who = format!("{}/{}", r.brain, r.model);
                let v = &r.answer.verdict;
                let mut rows = vec![(
                    at_ms,
                    kind::ANSWER,
                    json!({ "ask": a.id, "model": who, "items": v.kept, "blocked": v.blocked.len() })
                        .to_string(),
                )];
                for (item, why) in &v.blocked {
                    let data = json!({ "ask": a.id, "model": who, "item": item, "why": why });
                    rows.push((at_ms, kind::BLOCKED, data.to_string()));
                }
                self.store.append_events(rows).map_err(err)?;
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
                turn.items = v.kept.clone();
                turn.blocked = v.blocked.len();
                turn.model = Some(who);
            }
        }
        Ok(turn)
    }

    /// 지난 대화, 오래된 것부터. 답에 `ask` 번호가 없으면(터미널 기록) 바로 앞의 답 없는 물음에 붙인다
    pub fn turns(&self, limit: usize) -> Result<Vec<Turn>, String> {
        let rows = self
            .store
            .recent_events(&[kind::ASK, kind::ANSWER], limit * 2 + 1)
            .map_err(err)?;
        let mut turns: Vec<Turn> = Vec::new();
        for r in rows {
            let data: Value = serde_json::from_str(&r.data).unwrap_or(Value::Null);
            if r.kind == kind::ASK {
                turns.push(Turn {
                    id: r.id,
                    at: r.at,
                    question: data["question"].as_str().unwrap_or("").to_string(),
                    items: vec![],
                    blocked: 0,
                    error: None,
                    model: None,
                    pending: true,
                });
                continue;
            }
            let target = match data["ask"].as_i64() {
                Some(id) => turns.iter_mut().find(|t| t.id == id),
                None => turns.iter_mut().rev().find(|t| t.pending),
            };
            let Some(t) = target else { continue };
            t.pending = false;
            t.items = serde_json::from_value(data["items"].clone()).unwrap_or_default();
            t.blocked = data["blocked"].as_u64().unwrap_or(0) as usize;
            t.error = data["error"].as_str().map(str::to_string);
            t.model = data["model"].as_str().map(str::to_string);
        }
        let skip = turns.len().saturating_sub(limit);
        Ok(turns.into_iter().skip(skip).collect())
    }

    /// 무언가 있었던 마지막 세션
    pub fn previous(&self) -> Result<Option<Recap>, String> {
        let Some(row) = self.store.last_session().map_err(err)? else {
            return Ok(None);
        };
        Ok(Some(Recap {
            started_at: row.started_at,
            ended_at: row.ended_at.unwrap_or(row.started_at),
            summary: row.summary,
            open_questions: serde_json::from_str(&row.open_questions).unwrap_or_default(),
            focus: serde_json::from_str(&row.focus).unwrap_or_default(),
        }))
    }

    /// 세션 하나를 모델 없이 압축한다. 아무 일도 없던 세션은 요약을 비워 둔다(지난 세션으로 치지 않는다)
    pub(crate) fn compact(&mut self, id: i64, started: u64, ended: u64) -> Result<(), String> {
        let count = |k: &str| -> Result<usize, String> {
            Ok(self
                .store
                .events_between(k, started, ended)
                .map_err(err)?
                .len())
        };
        let typed = self
            .store
            .typed_chars_between(started, ended)
            .map_err(err)?;
        let paragraphs_done = count(kind::PARAGRAPH_DONE)?;
        let cards = count(kind::CARD_ADDED)?;
        let questions: Vec<String> = self
            .store
            .events_between(kind::ASK, started, ended)
            .map_err(err)?
            .iter()
            .filter_map(|e| {
                let v: Value = serde_json::from_str(&e.data).ok()?;
                v["question"].as_str().map(str::to_string)
            })
            .collect();

        let mut parts = Vec::new();
        if typed > 0 {
            parts.push(format!("{typed}자 씀"));
        }
        if paragraphs_done > 0 {
            parts.push(format!("문단 {paragraphs_done}개 완성"));
        }
        if cards > 0 {
            parts.push(format!("자료 {cards}장"));
        }
        if !questions.is_empty() {
            parts.push(format!("질문 {}개", questions.len()));
        }
        let summary = parts.join(" · ");
        let focus = if summary.is_empty() {
            vec![]
        } else {
            keyword::top(&recent_text(self.tracker.doc(), 3), 5)
        };
        let open: Vec<&String> = questions.iter().rev().take(3).rev().collect();
        let row = SessionRow {
            id,
            started_at: started,
            ended_at: Some(ended),
            summary: summary.clone(),
            open_questions: serde_json::to_string(&open).unwrap_or_else(|_| "[]".into()),
            focus: serde_json::to_string(&focus).unwrap_or_else(|_| "[]".into()),
        };
        self.store.finish_session(&row).map_err(err)?;
        let data = json!({
            "session": id, "started_at": started, "ended_at": ended, "summary": summary,
            "typed": typed, "paragraphs_done": paragraphs_done, "cards": cards,
            "questions": questions.len(), "focus": focus,
        });
        self.store
            .append_event(ended, kind::COMPACTION, &data.to_string())
            .map_err(err)?;
        Ok(())
    }

    /// 맥락 항목과 두뇌로 갈 글. 목적과 고정한 결정은 `AskRequest`의 제자리로 가므로 글이 없다
    pub(crate) fn context(
        &self,
        cursor: Option<usize>,
        clock: Clock,
    ) -> Result<Vec<(ContextItem, Option<ContextPart>)>, String> {
        let mut out = Vec::new();
        let item = |key, label: String, fixed| ContextItem {
            key,
            label,
            fixed,
            ranges: vec![],
        };
        let part = |tag: &str, body: String| {
            Some(ContextPart {
                tag: tag.into(),
                body: keep_tail(&body, MAX_PART_CHARS),
            })
        };

        if !self.purpose.is_blank() {
            out.push((item("purpose", "목적".into(), true), None));
        }
        let pins = self.store.pins().map_err(err)?;
        if !pins.is_empty() {
            out.push((
                item("pins", format!("고정한 결정 {}", pins.len()), true),
                None,
            ));
        }

        let (near, ranges) = near_cursor(self.tracker.doc(), cursor);
        if !near.is_empty() {
            let label = format!("쓰는 곳 문단 {}", near.len());
            let mut it = item("near", label, false);
            it.ranges = ranges;
            out.push((it, part("near", near.join("\n\n"))));
        }

        let now = self.now(clock)?;
        if !now.focus.is_empty() {
            let mut body = format!("초점 낱말: {}", now.focus.join(", "));
            if !now.purpose.missing.is_empty() {
                body.push_str(&format!(
                    "\n목적 낱말 중 아직 안 나온 것: {}",
                    now.purpose.missing.join(", ")
                ));
            }
            let label = format!(
                "지금 초점 {}",
                now.focus
                    .iter()
                    .take(3)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("·")
            );
            out.push((item("now", label, false), part("now", body)));
        }

        // 지운 낱말은 자료를 찾는 데 쓰일 수 있고, 사용자가 끌 수 있다(기획서 원칙). 여기서는 칸에서 뺄 수 있다
        if !now.hesitations.is_empty() {
            let body = now
                .hesitations
                .iter()
                .map(|h| {
                    format!(
                        "문장: {}\n지운 표현: {}",
                        h.sentence.trim(),
                        h.deleted.trim()
                    )
                })
                .collect::<Vec<_>>()
                .join("\n\n");
            let label = format!("망설인 곳 {}", now.hesitations.len());
            out.push((item("hesitations", label, false), part("hesitations", body)));
        }

        let cards: Vec<_> = self
            .cards()?
            .into_iter()
            .filter(|c| !matches!(c.status, CardStatus::Bad | CardStatus::Faded))
            .take(CONTEXT_CARDS)
            .collect();
        if !cards.is_empty() {
            let body = cards
                .iter()
                .map(|c| {
                    let src = c
                        .sources
                        .iter()
                        .map(|s| format!("{} <{}>", s.title, s.locator))
                        .collect::<Vec<_>>()
                        .join("; ");
                    format!(
                        "[{}] {}: {} (출처: {src})",
                        card_kind(c.kind),
                        c.about,
                        c.summary
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            let label = format!("모은 자료 {}", cards.len());
            out.push((item("cards", label, false), part("cards", body)));
        }

        // 검토 보기를 켰으면 반박과 견딘 주장(본문의 그 문장에 표시된다)
        for (it, p) in self.review_context()? {
            let body = keep_tail(&p.body, MAX_PART_CHARS);
            out.push((it, Some(ContextPart { body, ..p })));
        }

        // 서재에서 찾은 조각(자료, 내 다른 글, 지난 대화). 앱이 쓰는 곳 문단으로 찾아 넣어 둔다
        // 이미 카드가 된 곳은 "모은 자료"로 들어가므로 뺀다
        let carded = self.store.card_locators().map_err(err)?;
        let hits: Vec<_> = self
            .library
            .iter()
            .filter(|h| !carded.contains(&h.key()))
            .take(crate::library::CONTEXT_HITS)
            .cloned()
            .collect();
        if !hits.is_empty() {
            let label = format!("서재 {}", hits.len());
            out.push((
                item("library", label, false),
                part("library", crate::library::context_body(&hits)),
            ));
        }

        let history: Vec<Turn> = self
            .turns(HISTORY_TURNS)?
            .into_iter()
            .filter(|t| !t.pending && t.error.is_none())
            .collect();
        if !history.is_empty() {
            let body = history
                .iter()
                .map(|t| {
                    let a = t
                        .items
                        .iter()
                        .map(|i| format!("- [{}] {}", item_kind(i.kind), i.text))
                        .collect::<Vec<_>>()
                        .join("\n");
                    format!("물음: {}\n답:\n{a}", t.question)
                })
                .collect::<Vec<_>>()
                .join("\n\n");
            let label = format!("지난 대화 {}", history.len());
            out.push((item("history", label, false), part("history", body)));
        }

        if let Some(r) = self.previous()? {
            let mut body = r.summary.clone();
            if !r.focus.is_empty() {
                body.push_str(&format!("\n초점 낱말: {}", r.focus.join(", ")));
            }
            if !r.open_questions.is_empty() {
                body.push_str(&format!("\n그때 물은 것: {}", r.open_questions.join(" / ")));
            }
            out.push((
                item("previous", "지난 세션".into(), false),
                part("previous_session", body),
            ));
        }
        Ok(out)
    }
}

/// 커서가 있는 문단과 앞뒤 문단. 커서를 모르면 마지막 세 문단
/// 커서 문단과 앞뒤(커서가 없으면 마지막 세 문단). 문단 글과 그 편집기 위치(UTF-16)
pub(crate) fn near_cursor(doc: &str, cursor: Option<usize>) -> (Vec<String>, Vec<[usize; 2]>) {
    let spans = paragraph_spans(doc);
    if spans.is_empty() {
        return (vec![], vec![]);
    }
    let (from, to) = match cursor {
        Some(pos) => {
            let byte = byte_of_utf16(doc, pos);
            let at = spans.iter().rposition(|&(a, _)| a <= byte).unwrap_or(0);
            (at.saturating_sub(1), (at + 2).min(spans.len()))
        }
        None => (spans.len().saturating_sub(3), spans.len()),
    };
    let utf16 = |b: usize| doc[..b].encode_utf16().count();
    spans[from..to]
        .iter()
        .map(|&(a, b)| {
            let text = paragraphs(&doc[a..b]).concat();
            (text, [utf16(a), utf16(b)])
        })
        .unzip()
}

/// `text::paragraphs`와 같은 나누기(빈 줄 사이)인데 바이트 위치를 준다. 끝의 공백은 뺀다
fn paragraph_spans(doc: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut cur: Option<(usize, usize)> = None;
    let mut at = 0;
    for line in doc.split_inclusive('\n') {
        let body = line.trim_end_matches(['\n', '\r']);
        if body.trim().is_empty() {
            out.extend(cur.take());
        } else {
            let end = at + body.trim_end().len();
            cur = Some((cur.map_or(at, |(a, _)| a), end));
        }
        at += line.len();
    }
    out.extend(cur);
    out
}

fn recent_text(doc: &str, n: usize) -> String {
    let paras = paragraphs(doc);
    paras[paras.len().saturating_sub(n)..].join("\n\n")
}

/// UTF-16 위치(편집기 위치)를 바이트 위치로. 넘치면 끝
pub(crate) fn byte_of_utf16(text: &str, pos: usize) -> usize {
    let mut units = 0;
    for (i, c) in text.char_indices() {
        if units >= pos {
            return i;
        }
        units += c.len_utf16();
    }
    text.len()
}

/// 너무 길면 뒤쪽(최근 것)을 남긴다
fn keep_tail(s: &str, max_chars: usize) -> String {
    let n = char_len(s);
    if n <= max_chars {
        return s.to_string();
    }
    s.chars().skip(n - max_chars).collect()
}

fn card_kind(k: CardKind) -> &'static str {
    match k {
        CardKind::Evidence => "근거",
        CardKind::Counter => "반론",
        CardKind::Definition => "정의",
        CardKind::Related => "관련",
    }
}

fn item_kind(k: ItemKind) -> &'static str {
    match k {
        ItemKind::Evidence => "근거",
        ItemKind::Counter => "반론",
        ItemKind::Structure => "구조",
        ItemKind::Gap => "빈틈",
        ItemKind::Info => "정보",
        ItemKind::Check => "확인",
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use yeobaek_brain::proxy::{Models, NoUsage, Proxy, Role};
    use yeobaek_core::edit::{Edit, Via};

    use super::*;
    use crate::session::now_ms;

    const DOC: &str = "긴 문맥에서 모델은 가운데 정보를 잘 쓰지 못한다는 관찰이 여러 번 보고되었다.\n\n\
                       이 글은 그 원인을 위치 인코딩에서 찾는다.\n\n세 번째 문단이다.";

    const PURPOSE: &str = "## 한 문장으로\n\n앞부분 손실은 위치 인코딩 탓이다\n";

    fn temp_doc(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("yeobaek-talk-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("목적.txt"), PURPOSE).unwrap();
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

    fn mock() -> Proxy {
        let m = Models {
            chat: "mock/echo".into(),
            auto: "mock/echo".into(),
            make: "mock/echo".into(),
            photo: String::new(),
        };
        Proxy::connect_role(&m, Role::Chat).unwrap()
    }

    /// 끝에 붙여 쓰고, 한 표현을 썼다 지우고, 멈춘다
    fn write_and_hesitate(s: &mut Session, at: u64) {
        let end = s.tracker.doc().encode_utf16().count();
        let phrase = "아마도 거의 확실히";
        let edit = |pos, del: &str, ins: &str, via| Edit {
            at_ms: at,
            pos,
            deleted: del.into(),
            inserted: ins.into(),
            via,
            make: None,
        };
        let mut edits = vec![edit(end, "", phrase, Via::Type)];
        edits.extend(phrase.char_indices().rev().map(|(i, c)| {
            edit(
                end + phrase[..i].encode_utf16().count(),
                &c.to_string(),
                "",
                Via::Delete,
            )
        }));
        edits.push(edit(end, "", " 앞부분이 문제다.", Via::Type));
        s.record(&edits, None).unwrap();
        s.record(&[], Some(clock(at + 5_000))).unwrap();
    }

    fn ask(s: &mut Session, q: &str, exclude: &[&str], at: u64) -> (Asking, Turn) {
        let exclude: Vec<String> = exclude.iter().map(|e| e.to_string()).collect();
        let a = s.begin_ask(q, Some(0), &exclude, clock(at)).unwrap();
        let r = mock().ask(&a.req, &mut NoUsage);
        let t = s.finish_ask(&a, &r, "2026-12-19", at + 1).unwrap();
        (a, t)
    }

    #[test]
    fn ask_uses_only_visible_context_and_records_answer() {
        let path = temp_doc("ask");
        let (mut s, _) = Session::open(&path).unwrap();
        let t0 = now_ms();
        write_and_hesitate(&mut s, t0 + 1);

        let keys: Vec<_> = s
            .chat_view(Some(0), clock(t0 + 6_000))
            .unwrap()
            .context
            .iter()
            .map(|c| (c.key, c.fixed))
            .collect();
        assert_eq!(keys[0], ("purpose", true));
        assert!(keys.contains(&("near", false)) && keys.contains(&("hesitations", false)));

        // 망설인 곳을 빼고 묻는다
        let (a, t) = ask(&mut s, "근거가 충분해?", &["hesitations"], t0 + 7_000);
        let sent = yeobaek_brain::wire::ask_message(&a.req);
        assert!(sent.contains("<purpose>") && sent.contains("<near>"));
        assert!(
            !sent.contains("아마도"),
            "뺀 항목(지운 표현)은 가지 않는다: {sent}"
        );
        assert!(!sent.contains("세 번째 문단"), "커서 근처 문단만 간다");

        // 시험 두뇌는 맥락의 가장 긴 문장을 되풀이한다. 차단 함수가 막는다
        assert_eq!(t.items.len(), 2, "{:?}\n{sent}", t.items);
        assert_eq!(t.blocked, 1);
        assert_eq!(s.store().event_count(kind::ANSWER).unwrap(), 1);
        assert_eq!(s.store().event_count(kind::BLOCKED).unwrap(), 1);
        assert_eq!(s.store().usage_on("2026-12-19").unwrap()[0].2.input, 10);

        // 망설인 곳을 빼지 않으면 지운 표현도 간다(사용자가 칸에서 볼 수 있다)
        let (a, _) = ask(&mut s, "다시", &[], t0 + 8_000);
        assert!(yeobaek_brain::wire::ask_message(&a.req).contains("아마도 거의 확실히"));
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    /// 7단계 기준: 앱을 다시 열어도 대화와 맥락이 이어진다
    #[test]
    fn reopening_continues_chat_and_previous_session() {
        let path = temp_doc("reopen");
        let (mut s, _) = Session::open(&path).unwrap();
        let t0 = now_ms();
        write_and_hesitate(&mut s, t0 + 1);
        ask(&mut s, "가운데 정보 손실의 근거는?", &[], t0 + 6_000);
        s.end_session(t0 + 10_000).unwrap();
        drop(s);

        let (s, _) = Session::open(&path).unwrap();
        let v = s.chat_view(None, clock(t0 + 20_000)).unwrap();
        assert_eq!(v.turns.len(), 1);
        assert_eq!(v.turns[0].question, "가운데 정보 손실의 근거는?");
        assert_eq!(v.turns[0].items.len(), 2);
        let p = v.previous.expect("지난 세션");
        assert!(
            p.summary.contains("자 씀") && p.summary.contains("질문 1개"),
            "{}",
            p.summary
        );
        assert_eq!(p.open_questions, ["가운데 정보 손실의 근거는?"]);
        assert!(!p.focus.is_empty());
        let keys: Vec<_> = v.context.iter().map(|c| c.key).collect();
        assert!(
            keys.contains(&"history") && keys.contains(&"previous"),
            "{keys:?}"
        );
        // 목적은 압축하지 않는다: 원문 그대로 다시 들어간다
        let mut s = s;
        let a = s
            .begin_ask("이어서", None, &[], clock(t0 + 21_000))
            .unwrap();
        assert_eq!(a.req.purpose, PURPOSE);
        let sent = yeobaek_brain::wire::ask_message(&a.req);
        assert!(sent.contains("<previous_session>") && sent.contains("<history>"));
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn session_left_open_by_a_crash_is_compacted_on_next_open() {
        let path = temp_doc("crash");
        let (mut s, _) = Session::open(&path).unwrap();
        write_and_hesitate(&mut s, now_ms() + 1);
        drop(s); // end_session 없이 꺼짐

        let (s, _) = Session::open(&path).unwrap();
        let p = s.previous().unwrap().expect("닫지 못한 세션도 압축된다");
        assert!(p.summary.contains("자 씀"), "{}", p.summary);
        assert_eq!(s.store().event_count(kind::COMPACTION).unwrap(), 1);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn empty_session_is_not_a_previous_session() {
        let path = temp_doc("empty");
        let (mut s, _) = Session::open(&path).unwrap();
        s.end_session(now_ms() + 1).unwrap();
        s.end_session(now_ms() + 2).unwrap(); // 두 번 닫아도 한 번
        assert_eq!(s.store().event_count(kind::COMPACTION).unwrap(), 1);
        assert!(s.previous().unwrap().is_none());
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn terminal_answers_without_ask_id_pair_with_the_last_question() {
        let path = temp_doc("terminal");
        let (s, _) = Session::open(&path).unwrap();
        let st = s.store();
        st.append_event(1, kind::ASK, r#"{"question":"터미널에서 물음"}"#)
            .unwrap();
        st.append_event(
            2,
            kind::ANSWER,
            r#"{"model":"mock/echo","items":[{"kind":"check","text":"확인"}]}"#,
        )
        .unwrap();
        st.append_event(3, kind::ASK, r#"{"question":"답 없이 꺼짐"}"#)
            .unwrap();
        let turns = s.turns(10).unwrap();
        assert_eq!(turns.len(), 2);
        assert_eq!(turns[0].items[0].text, "확인");
        assert!(turns[1].pending);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn near_cursor_takes_neighbours() {
        let (near, ranges) = near_cursor(DOC, Some(0));
        assert_eq!(near.len(), 2);
        assert!(near[0].starts_with("긴 문맥"));
        // 범위는 편집기 위치(UTF-16)이고, 그 자리 글이 맥락에 가는 글과 같다
        let units: Vec<u16> = DOC.encode_utf16().collect();
        for (text, [a, b]) in near.iter().zip(&ranges) {
            assert_eq!(&String::from_utf16(&units[*a..*b]).unwrap(), text);
        }
        let (near, _) = near_cursor(DOC, None);
        assert_eq!(near.len(), 3);
        // 커서가 둘째 문단 가운데면 첫째~셋째
        let mid = DOC.find("원인").unwrap();
        let (near, _) = near_cursor(DOC, Some(DOC[..mid].encode_utf16().count()));
        assert_eq!(near.len(), 3);
        assert_eq!(byte_of_utf16("가a", 1), "가".len());
        assert_eq!(keep_tail("abcdef", 3), "def");
    }

    #[test]
    fn paragraph_spans_match_text_paragraphs() {
        for doc in [DOC, "\n\n  첫 줄  \n둘째 줄\r\n\n\n끝 ", "", "한 문단"] {
            let from_spans: Vec<String> = paragraph_spans(doc)
                .into_iter()
                .map(|(a, b)| paragraphs(&doc[a..b]).concat())
                .collect();
            assert_eq!(from_spans, paragraphs(doc), "{doc:?}");
        }
    }

    #[test]
    fn empty_question_is_refused() {
        let path = temp_doc("emptyq");
        let (mut s, _) = Session::open(&path).unwrap();
        assert!(s.begin_ask("  ", None, &[], clock(now_ms())).is_err());
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
