//! 쓸거리 추천: 가운데 칸 "추천 글". 무엇을 쓸지, 왜 그런지, 그 대목을 써 본 글, 근거를 보여준다.
//!
//! - 두 길로 돈다. 사용자가 누르면 써줘 두뇌로 바로. "멈추면 저절로"가 켜져 있으면 입력이 멈췄을 때 자동 수집 두뇌와
//!   그 하루 한도로([`Session::take_suggest`]: 10분에 한 번까지, 그사이 글이나 모은 자료가 늘었을 때만).
//! - 추천 글은 본문이 아니다. 써줘의 미리보기처럼 글마다 요청 번호(`make`·`made` 이벤트)를 받고, 사용자가 넣기를 누르면
//!   화면이 그 번호로 넣는다. [`Session::record`]가 글자까지 같은지 확인하고 작성 출처에 AI로 남긴다.
//! - 다시 쓰기([`Session::begin_rewrite`])는 추천 하나의 글만 바꾼다. 앞의 글도 기록에 남는다.
//! - 재료는 앱이 고르고 번호를 붙인다. 사용자가 머무는 문단은 커서나 마지막으로 고친 자리로 앱이 고르고, 두뇌에는 "지금 머무는 곳"이라고만
//!   알린다. 지운 글과 타이밍은 가지 않는다.
//! - 요청은 `suggest`, 답은 `suggested`, 다시 쓴 답은 `suggest_text`, 실패는 `suggest_failed`, 치운 것은 `suggest_off` 이벤트에 남는다.
//!   화면은 마지막 답(또는 보고 있던 답)과, 그 앞의 답에서 넣지도 치우지도 않은 것(지난 추천)을 보여준다.
//! - 문단 근거와 넣을 자리는 볼 때마다 지금 본문에서 다시 찾는다(`place.rs`).

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::json;
use yeobaek_brain::BrainError;
use yeobaek_brain::proxy::Routed;
use yeobaek_brain::suggest::{
    CardRef, Material, MaterialKind, Rewrite, SuggestRequest, Suggestion, Suggestions,
};
use yeobaek_core::card::CardStatus;
use yeobaek_core::now::purpose_fit;
use yeobaek_core::text::{char_len, one_line};
use yeobaek_store::kind;

use crate::block::without_markers;
use crate::library::{CONTEXT_HITS, from_talk};
use crate::place::{self, BRIEF_CHARS, Piece, begins};
use crate::session::{Clock, Session, err};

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
pub(crate) const FULL_CHARS: usize = 600;
/// 지금 머무는 문단은 추천 글이 그 끝에 이어지므로 더 길게
const HERE_CHARS: usize = 1_500;
/// 머무는 문단의 앞뒤 이만큼은 긴 글의 앞쪽이라도 길게 보낸다
const NEAR: usize = 2;
const ALREADY: usize = 20;
/// 긴 문단의 끝을 알아보려고 남기는 길이
const END_CHARS: usize = 40;
/// 화면과 기록에 남기는 근거의 길이
pub(crate) const BASIS_CHARS: usize = 160;
/// 보여 주는 지난 추천의 수
const PAST: usize = 9;
/// "이렇게 고쳐 줘"의 길이
const ASK_CHARS: usize = 500;

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct SuggestView {
    /// 보여 주는 묶음: 마지막 추천이나 화면이 보고 있던 것(없으면 아직 받지 않음)
    pub done: Option<SuggestDone>,
    /// 보고 있던 것 뒤에 새 추천이 온 때
    pub newer: Option<u64>,
    pub items: Vec<SuggestionView>,
    /// 앞의 답에서 넣지 않은 추천, 새것부터. 치운 것도 표시해서 준다(화면에서 되돌릴 수 있게)
    pub past: Vec<SuggestionView>,
    /// 누를 수 없는 까닭
    pub short: Option<String>,
    /// 저절로 하는 추천이 지금 도는 중이다(앱이 채운다)
    pub running: bool,
    /// 저절로 받게 켜 두었는데 쉬는 까닭(앱이 채운다)
    pub resting: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SuggestDone {
    pub event: i64,
    pub at: u64,
    pub brain: String,
    pub model: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SuggestionView {
    /// `suggested` 이벤트 번호와 그 안의 차례. 치우거나 다시 쓸 때 쓴다
    pub event: i64,
    pub index: usize,
    /// 이 추천의 글이 지금 본문에 있다. 고쳐 써서 사람 글이 된 것도 든다. 되돌리거나 지우면 다시 거짓이 된다
    pub placed: bool,
    /// 치웠다
    pub off: bool,
    /// 처음 쓴 것부터 다시 쓴 차례로. 마지막이 지금 것이다
    pub versions: Vec<VersionView>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct VersionView {
    pub what: String,
    pub why: String,
    /// 추천 글. 쓸 수 없는 글이었거나 글을 쓰기 전의 기록이면 빈 글
    pub text: String,
    /// 넣을 때 편집에 실어 보낼 요청 번호. 글이 없으면 없음
    pub make: Option<i64>,
    /// 넣을 자리: 이 문단(UTF-16 [from, to)) 바로 뒤. 모르거나 그 문단이 없어졌으면 없음(커서가 있는 문단 뒤에 넣는다)
    pub after: Option<[usize; 2]>,
    /// 그 문단의 끝
    pub tail: String,
    pub basis: Vec<BasisView>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BasisView {
    pub kind: MaterialKind,
    pub title: String,
    pub text: String,
    /// 문단 근거의 지금 자리(UTF-16 [from, to)). 고쳐 써서 없어졌으면 없음
    pub range: Option<[usize; 2]>,
    /// 모은 자료의 카드 번호. 화면이 정보 칸의 그 카드로 간다
    pub card: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PendingSuggest {
    pub path: PathBuf,
    /// suggest 이벤트 번호
    pub id: i64,
    pub req: SuggestRequest,
    /// 다시 쓰는 추천. 새로 받는 것이면 없음
    of: Option<Spot>,
    chars: usize,
    cards: usize,
}

/// 추천 하나의 자리
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
struct Spot {
    event: i64,
    index: usize,
}

/// suggest_off 이벤트
#[derive(Serialize, Deserialize)]
struct Dismissed {
    #[serde(flatten)]
    of: Spot,
    /// 치운 것을 되돌렸다
    #[serde(default)]
    back: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Kept {
    #[serde(flatten)]
    s: Suggestion,
    /// 추천 글의 요청 번호(make 이벤트)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    make: Option<i64>,
}

/// suggested 이벤트. 예전 기록에는 실패(`why`만 있다)도 섞여 있다
#[derive(Serialize, Deserialize)]
struct Stored {
    suggest: i64,
    brain: String,
    model: String,
    chars: usize,
    cards: usize,
    items: Vec<Kept>,
    dropped: Vec<(String, String)>,
}

/// suggest_text 이벤트
#[derive(Serialize, Deserialize)]
struct Rewritten {
    suggest: i64,
    brain: String,
    model: String,
    #[serde(flatten)]
    of: Spot,
    item: Kept,
}

pub(crate) fn cut(s: &str, n: usize) -> String {
    let s = one_line(s);
    if char_len(&s) <= n {
        return s;
    }
    format!("{}…", s.chars().take(n).collect::<String>())
}

fn own(m: &Material) -> bool {
    matches!(m.kind, MaterialKind::Paragraph | MaterialKind::Here)
}

/// 기록에 남은 재료가 지금 재료의 몇 번인가(1부터). 이제 재료에 없으면 끝에 더한다. 고쳐 써서 없어진 문단이면 없음
fn number(materials: &mut Vec<Material>, pieces: &[Piece], old: &Material) -> Option<usize> {
    let (found, fresh) = if own(old) {
        let at = place::find_end(pieces, old)?;
        let now = Material {
            text: cut(&pieces[at].line, FULL_CHARS),
            at: Some(at),
            ..old.clone()
        };
        (materials.iter().position(|m| m.at == Some(at)), now)
    } else {
        let same =
            |m: &Material| m.kind == old.kind && m.title == old.title && begins(&m.text, &old.text);
        (materials.iter().position(same), old.clone())
    };
    if let Some(i) = found {
        return Some(i + 1);
    }
    materials.push(fresh);
    Some(materials.len())
}

/// 글쓴이가 채우라고 남긴 대괄호. 출처 번호 `[1]`, 링크 `[글](주소)`, `[확인 필요]`는 아니다
fn blanks(text: &str) -> impl Iterator<Item = &str> {
    text.match_indices('[').filter_map(|(at, _)| {
        let (inner, rest) = text[at + 1..].split_once(']')?;
        let open = inner.chars().any(char::is_alphabetic)
            && !inner.contains(['[', '\n'])
            && inner != "확인 필요"
            && !rest.starts_with('(');
        open.then(|| &text[at..at + inner.len() + 2])
    })
}

impl Session {
    /// 지금까지의 답, 오래된 것부터
    fn suggested(&self) -> Result<Vec<(i64, u64, Stored)>, String> {
        let mut all: Vec<(i64, u64, Stored)> = self
            .store
            .recent_events(&[kind::SUGGESTED], 10 * ALREADY)
            .map_err(err)?
            .into_iter()
            .filter_map(|e| Some((e.id, e.at, serde_json::from_str(&e.data).ok()?)))
            .collect();
        // 빈 답과 예전 기록에 섞인 실패는 몫으로 세지 않는다
        let mut full = 0;
        let oldest = all.iter().rposition(|a| {
            full += usize::from(!a.2.items.is_empty());
            full == ALREADY
        });
        all.drain(..oldest.unwrap_or(0));
        Ok(all)
    }

    /// 다시 쓴 추천, 자리마다 쓴 차례로
    fn rewritten(&self) -> Result<HashMap<Spot, Vec<Kept>>, String> {
        let events = self
            .store
            .recent_events(&[kind::SUGGEST_TEXT], 100)
            .map_err(err)?;
        let mut out: HashMap<Spot, Vec<Kept>> = HashMap::new();
        for e in events {
            if let Ok(r) = serde_json::from_str::<Rewritten>(&e.data) {
                out.entry(r.of).or_default().push(r.item);
            }
        }
        Ok(out)
    }

    /// 사람이 쓴 글자 수. 화면의 "본문 n자"처럼 띄어쓰기도 센다. AI가 쓴 곳은 가려져서 한 칸으로 줄어든다
    pub(crate) fn human_chars(&self) -> usize {
        char_len(&one_line(&self.human_doc()))
    }

    fn too_short(&self) -> Option<String> {
        (self.human_chars() < MIN_CHARS && self.purpose.has_no_topic())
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
                || self.gathered_count()? > last.cards;
            if !grown || clock.now_ms.saturating_sub(*at) < SUGGEST_GAP_MS {
                return Ok(None);
            }
        }
        self.begin_suggest(None, clock, true).map(Some)
    }

    /// 재료를 모아 요청을 만든다. 요청에는 무엇을 몇 개 보냈는지만 남긴다(본문은 이미 편집 이벤트에 있다).
    /// `cursor`는 편집기 위치(UTF-16). 모르면 마지막으로 고친 자리에 머무는 것으로 본다
    pub fn begin_suggest(
        &mut self,
        cursor: Option<usize>,
        clock: Clock,
        auto: bool,
    ) -> Result<PendingSuggest, String> {
        self.can_suggest()?;
        let pieces = place::pieces(self.tracker.doc(), FULL_CHARS);
        let materials = self.materials(&pieces, cursor, auto)?;
        let already = {
            let mut a: Vec<String> = self
                .suggested()?
                .into_iter()
                .flat_map(|(_, _, s)| s.items)
                .map(|i| i.s.what)
                .collect();
            a.split_off(a.len().saturating_sub(ALREADY))
        };
        let note = json!({ "auto": auto, "materials": materials.len() });
        let req = SuggestRequest {
            materials,
            already,
            ..Default::default()
        };
        self.send_suggest(req, None, note, clock)
    }

    /// 추천 하나의 글을 다시 쓴다. `version`은 보고 있던 글(0부터), `ask`는 어떻게 고칠지 적은 말(비었으면 다르게)
    pub fn begin_rewrite(
        &mut self,
        (event, index, version): (i64, usize, usize),
        ask: &str,
        cursor: Option<usize>,
        clock: Clock,
    ) -> Result<PendingSuggest, String> {
        self.can_suggest()?;
        let of = Spot { event, index };
        let first = self
            .suggested()?
            .into_iter()
            .find(|(id, _, _)| *id == event)
            .and_then(|(_, _, s)| s.items.into_iter().nth(index));
        let again = self.rewritten()?.remove(&of).unwrap_or_default();
        let old = first
            .into_iter()
            .chain(again)
            .nth(version)
            .ok_or("그 추천을 찾지 못했습니다")?
            .s;
        let ask: String = ask.trim().chars().take(ASK_CHARS).collect();
        let pieces = place::pieces(self.tracker.doc(), FULL_CHARS);
        let mut materials = self.materials(&pieces, cursor, false)?;
        let mut basis: Vec<usize> = Vec::new();
        for b in &old.basis {
            basis.extend(number(&mut materials, &pieces, b));
        }
        if basis.is_empty() {
            // 근거로 삼은 문단을 모두 고쳐 썼다: 그때의 글로 다시 쓴다
            materials.extend(old.basis.first().cloned());
            basis.push(materials.len());
        }
        let after = old.after.as_ref();
        let after = after.and_then(|a| number(&mut materials, &pieces, a));
        let note = json!({
            "auto": false, "materials": materials.len(), "of": of, "ask": ask,
        });
        let req = SuggestRequest {
            materials,
            rewrite: Some(Rewrite {
                what: old.what,
                why: old.why,
                basis,
                after,
                text: old.text,
                ask,
            }),
            ..Default::default()
        };
        self.send_suggest(req, Some(of), note, clock)
    }

    fn can_suggest(&self) -> Result<(), String> {
        if let Some(why) = self.too_short() {
            return Err(why);
        }
        if self.is_out_of_sync() {
            return Err("본문을 다시 맞추는 중입니다. 잠시 뒤에 눌러 주세요".into());
        }
        Ok(())
    }

    fn send_suggest(
        &mut self,
        mut req: SuggestRequest,
        of: Option<Spot>,
        note: serde_json::Value,
        clock: Clock,
    ) -> Result<PendingSuggest, String> {
        req.draft = self.tracker.doc().to_string();
        let id = self
            .store
            .append_event(clock.now_ms, kind::SUGGEST, &note.to_string())
            .map_err(err)?;
        // 다시 쓰는 동안과 그 뒤 잠시도 저절로 바꾸지 않는다(보고 있는 추천이 사라지지 않게)
        self.last_suggest = Some(clock.now_ms);
        Ok(PendingSuggest {
            path: self.path().to_path_buf(),
            id,
            req,
            of,
            chars: self.human_chars(),
            cards: self.gathered_count()?,
        })
    }

    /// `auto`(저절로 부름)면 가져온 지난 대화의 구절과 그것으로 만든 카드를 뺀다
    pub(crate) fn materials(
        &self,
        pieces: &[Piece],
        cursor: Option<usize>,
        auto: bool,
    ) -> Result<Vec<Material>, String> {
        let m = |kind, title: &str, text: String| Material {
            kind,
            title: title.into(),
            text,
            card: None,
            at: None,
            prev: None,
            end: None,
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
        // 머무는 문단: 커서가 있는 문단([`place::here`]).
        // 커서를 모르면 마지막으로 고친 자리, 아직 안 썼으면 마지막 문단
        let at = cursor.or(self.last_edit).unwrap_or(usize::MAX);
        let here = place::here(pieces, at);
        for (i, p) in pieces.iter().enumerate() {
            let near = here.abs_diff(i) <= NEAR;
            let left = pieces.len() - i;
            if left > PARAGRAPHS && !near {
                continue;
            }
            let (kind, max) = if here == i {
                (MaterialKind::Here, HERE_CHARS)
            } else if left <= FULL_PARAGRAPHS || near {
                (MaterialKind::Paragraph, FULL_CHARS)
            } else {
                (MaterialKind::Paragraph, BRIEF_CHARS)
            };
            let skip = char_len(&p.line).checked_sub(END_CHARS);
            let long = skip.filter(|s| s + END_CHARS > BASIS_CHARS);
            out.push(Material {
                at: Some(i),
                prev: place::twin(pieces, i).then(|| {
                    i.checked_sub(1)
                        .map_or(String::new(), |j| cut(&pieces[j].line, BRIEF_CHARS))
                }),
                end: long.map(|s| p.line.chars().skip(s).collect()),
                ..m(kind, "", cut(&p.line, max))
            });
        }
        for c in self
            .cards()?
            .into_iter()
            .filter(|c| !matches!(c.status, CardStatus::Bad | CardStatus::Faded))
            .filter(|c| !(auto && from_talk(&c.sources)))
            .take(CARDS)
        {
            let quoted = c.sources.iter().find(|s| s.quote.is_some());
            let source = quoted.or(c.sources.first()).cloned();
            let quote = source.as_ref().and_then(|s| s.quote.clone());
            let text = [c.about, c.summary, quote.unwrap_or_default()]
                .into_iter()
                .filter(|s| !s.trim().is_empty())
                .collect::<Vec<_>>()
                .join(" / ");
            let title = source.as_ref().map_or("", |s| s.title.as_str());
            out.push(Material {
                kind: MaterialKind::Card,
                title: cut(title, 80),
                text: cut(&text, 400),
                card: source.map(|s| CardRef {
                    id: c.id,
                    title: s.title,
                    locator: s.locator,
                }),
                at: None,
                prev: None,
                end: None,
            });
        }
        let hits = if auto {
            self.library_unasked()
        } else {
            self.library.iter().take(CONTEXT_HITS).cloned().collect()
        };
        for h in &hits {
            out.push(m(
                MaterialKind::Library,
                &crate::library::source_label(h),
                cut(&h.text, 400),
            ));
        }
        Ok(out)
    }

    /// 답을 기록하고 추천의 수를 준다. 실패도 남긴다.
    pub fn finish_suggest(
        &mut self,
        p: &PendingSuggest,
        result: &Result<Routed<Suggestions>, BrainError>,
        at_ms: u64,
    ) -> Result<usize, String> {
        let failed = |s: &Self, why: String| {
            let data = json!({ "suggest": p.id, "why": why }).to_string();
            s.store
                .append_event(at_ms, kind::SUGGEST_FAILED, &data)
                .map_err(err)?;
            Err(why)
        };
        let r = match result {
            Ok(r) => r,
            Err(e) => return failed(self, e.to_string()),
        };
        let usable = |s: &Suggestion| p.of.is_none() || !s.text.is_empty();
        if p.of.is_some() && !r.answer.items.iter().any(usable) {
            let mut dropped = r.answer.dropped.iter().map(|d| d.1);
            let why = match dropped.find(|w| *w != "too_many") {
                Some("text_too_long") => "다시 쓴 글이 너무 길어 버렸습니다",
                Some("text_echoes_draft") => "다시 쓴 글이 본문을 되풀이해 버렸습니다",
                _ => "다시 쓴 글을 쓸 수 없어 버렸습니다",
            };
            return failed(self, format!("{why}. 앞의 글은 그대로 있습니다"));
        }
        let mut items = Vec::new();
        for s in r.answer.items.iter().filter(|s| usable(s)) {
            items.push(self.keep_suggestion(p.id, s, r, at_ms)?);
        }
        let (brain, model, count) = (r.brain.clone(), r.model.clone(), items.len());
        let data = match (p.of, items.pop()) {
            (Some(of), Some(item)) => serde_json::to_string(&Rewritten {
                suggest: p.id,
                brain,
                model,
                of,
                item,
            }),
            (_, last) => serde_json::to_string(&Stored {
                suggest: p.id,
                brain,
                model,
                chars: p.chars,
                cards: p.cards,
                items: items.into_iter().chain(last).collect(),
                dropped: r
                    .answer
                    .dropped
                    .iter()
                    .map(|(what, why)| (what.clone(), why.to_string()))
                    .collect(),
            }),
        }
        .map_err(|e| e.to_string())?;
        let kind = match p.of {
            Some(_) => kind::SUGGEST_TEXT,
            None => kind::SUGGESTED,
        };
        self.store.append_event(at_ms, kind, &data).map_err(err)?;
        Ok(count)
    }

    /// 추천 글을 써줘의 미리보기처럼 남긴다. 그 요청 번호로만 본문에 넣을 수 있다
    fn keep_suggestion(
        &mut self,
        suggest: i64,
        s: &Suggestion,
        r: &Routed<Suggestions>,
        at_ms: u64,
    ) -> Result<Kept, String> {
        let mut s = s.clone();
        for b in s.basis.iter_mut().chain(&mut s.after) {
            b.text = cut(&b.text, BASIS_CHARS);
        }
        if s.text.is_empty() {
            return Ok(Kept { s, make: None });
        }
        let asked = json!({ "instruction": s.what, "suggest": suggest });
        let who = format!("{}/{}", r.brain, r.model);
        let id = self.keep_text(&asked, &who, &s.text, at_ms)?;
        Ok(Kept { s, make: Some(id) })
    }

    /// 옆 칸의 AI 글을 써줘의 미리보기처럼 남기고 요청 번호를 준다
    pub(crate) fn keep_text(
        &mut self,
        asked: &serde_json::Value,
        who: &str,
        text: &str,
        at_ms: u64,
    ) -> Result<i64, String> {
        let id = self
            .store
            .append_event(at_ms, kind::MAKE, &asked.to_string())
            .map_err(err)?;
        let made = json!({ "make": id, "model": who, "text": text });
        self.store
            .append_event(at_ms, kind::MADE, &made.to_string())
            .map_err(err)?;
        self.previews.insert(id, text.to_string());
        Ok(id)
    }

    /// 추천 하나를 치우거나(`off`) 치운 것을 되돌린다. 치워도 되돌려도 같은 것을 다시 추천하지는 않는다
    pub fn dismiss_suggestion(
        &mut self,
        (event, index): (i64, usize),
        off: bool,
        at_ms: u64,
    ) -> Result<(), String> {
        let of = Spot { event, index };
        let data = serde_json::to_string(&Dismissed { of, back: !off });
        self.store
            .append_event(at_ms, kind::SUGGEST_OFF, &data.map_err(|e| e.to_string())?)
            .map_err(err)?;
        Ok(())
    }

    fn dismissed(&self) -> Result<HashSet<Spot>, String> {
        let mut out = HashSet::new();
        for e in self
            .store
            .recent_events(&[kind::SUGGEST_OFF], 200)
            .map_err(err)?
        {
            match serde_json::from_str::<Dismissed>(&e.data) {
                Ok(d) if d.back => out.remove(&d.of),
                Ok(d) => out.insert(d.of),
                Err(_) => false,
            };
        }
        Ok(out)
    }

    /// `shown`은 화면이 보고 있는 묶음(`suggested` 이벤트). 그 뒤에 새 추천이 왔어도 그것을 준다. 없으면 마지막 것
    pub fn suggest_view(&self, shown: Option<i64>) -> Result<SuggestView, String> {
        let mut out = SuggestView {
            short: self.too_short(),
            ..Default::default()
        };
        let mut all = self.suggested()?;
        all.retain(|a| !a.2.items.is_empty());
        if let Some(i) = all.iter().position(|a| Some(a.0) == shown) {
            out.newer = all.split_off(i + 1).last().map(|a| a.1);
        }
        let Some((event, at, last)) = all.pop() else {
            return Ok(out);
        };
        let doc = self.tracker.doc();
        let pieces = place::pieces(doc, FULL_CHARS);
        let makes: HashSet<i64> = self.prov.makes_by_line(doc).iter().map(|m| m.1).collect();
        let off = self.dismissed()?;
        let mut again = self.rewritten()?;
        let mut view = |event: i64, (index, first): (usize, Kept)| {
            let spot = Spot { event, index };
            let versions: Vec<Kept> = [first]
                .into_iter()
                .chain(again.remove(&spot).unwrap_or_default())
                .collect();
            let made = |k: &Kept| k.make.is_some_and(|m| makes.contains(&m));
            SuggestionView {
                event,
                index,
                placed: versions.iter().any(made),
                off: off.contains(&spot),
                versions: versions.into_iter().map(|k| version(&pieces, k)).collect(),
            }
        };
        let numbered = |items: Vec<Kept>| items.into_iter().enumerate();
        out.items = numbered(last.items).map(|k| view(event, k)).collect();
        let mut left = PAST;
        'past: for (event, _, s) in all.into_iter().rev() {
            for k in numbered(s.items) {
                let v = view(event, k);
                if v.placed {
                    continue;
                }
                if !v.off {
                    if left == 0 {
                        break 'past;
                    }
                    left -= 1;
                }
                out.past.push(v);
            }
        }
        out.done = Some(SuggestDone {
            event,
            at,
            brain: last.brain,
            model: last.model,
        });
        Ok(out)
    }

    /// AI가 쓴 글을 넣을 때 있던 빈칸(`[나무가 베이던 날 본 것]`) 가운데 본문에 아직 있는 것. 변환할 때 알린다
    pub(crate) fn open_blanks(&self) -> Result<Vec<String>, String> {
        let doc = self.tracker.doc();
        let mut out: Vec<String> = Vec::new();
        for e in self
            .store
            .recent_events(&[kind::AI_INSERT, kind::AI_REPLACE], 1000)
            .map_err(err)?
        {
            let data: serde_json::Value = serde_json::from_str(&e.data).unwrap_or_default();
            let text = data["ins"].as_str().unwrap_or_default();
            // 글 끝의 출처 목록에는 `[PDF] 제목`처럼 대괄호가 든 제목이 있다
            let own = text.split("\n\n[1] ").next().unwrap_or_default();
            for b in blanks(own) {
                if doc.contains(b) && !out.iter().any(|o| o == b) {
                    out.push(b.to_string());
                }
            }
        }
        Ok(out)
    }
}

/// 기록에 남은 문단의 지금 자리
fn piece<'a>(pieces: &'a [Piece], old: &Material) -> Option<&'a Piece> {
    place::find(pieces, old).map(|i| &pieces[i])
}

fn version(pieces: &[Piece], Kept { s, make }: Kept) -> VersionView {
    // 기록에는 문단의 앞머리만 있다. 지금 문단의 끝까지 찾아 그 뒤에 넣는다
    let after = s
        .after
        .and_then(|a| place::find_end(pieces, &a))
        .map(|i| &pieces[i]);
    let basis = |b: Material| BasisView {
        range: own(&b)
            .then(|| piece(pieces, &b).map(|p| p.range))
            .flatten(),
        kind: b.kind,
        title: b.title,
        text: b.text,
        card: b.card.map(|c| c.id),
    };
    VersionView {
        what: s.what,
        why: s.why,
        text: s.text,
        make,
        after: after.map(|p| p.range),
        tail: after.map(|p| place::tail(&p.line)).unwrap_or_default(),
        basis: s.basis.into_iter().map(basis).collect(),
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use yeobaek_brain::Usage;
    use yeobaek_brain::proxy::{Models, NoUsage, Proxy};
    use yeobaek_core::edit::Via;
    use yeobaek_store::Store;

    use super::*;
    use crate::session::tests::edit;

    const BODY: &str = "우리 동네 느티나무가 지난봄에 베였다. 그 자리는 이제 주차장이다.\n\n\
        그해 여름 골목은 유난히 더웠다. 나무가 없어서 그랬을 것이다. 저녁이면 할머니들이 앉아 있던 평상도 함께 사라졌다.\n\n\
        구청은 뿌리가 보도블록을 들어 올려서 어쩔 수 없었다고 했다. 다른 방법은 없었을까 오래 생각했다.\n\n[[블록 1]]";
    const PURPOSE: &str = "# 목적\n\n## 하고 싶은 말\n\n도시의 큰 나무를 지키는 일은 더위를 견디는 가장 싼 방법이다\n\n## 다루지 않을 내용\n\n\n";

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

    /// 두뇌가 이 추천 하나를 냈다고 친다
    fn says(s: Suggestion) -> Result<Routed<Suggestions>, BrainError> {
        Ok(Routed {
            answer: Suggestions {
                items: vec![s],
                dropped: vec![],
                usage: Usage::default(),
            },
            brain: "mock".into(),
            model: "echo".into(),
        })
    }

    fn view(s: &Session) -> SuggestView {
        s.suggest_view(None).unwrap()
    }

    /// 답을 기록하고 지금 볼 것을 준다
    fn finish(
        s: &mut Session,
        p: &PendingSuggest,
        r: &Result<Routed<Suggestions>, BrainError>,
        at_ms: u64,
    ) -> SuggestView {
        s.finish_suggest(p, r, at_ms).unwrap();
        view(s)
    }

    /// 앞의 것과 다른 추천
    fn another(p: &PendingSuggest) -> Suggestion {
        Suggestion {
            what: "앞쪽에 이을 것".into(),
            why: "비어 있습니다".into(),
            basis: vec![p.req.materials[0].clone()],
            text: "앞쪽에 이을 글이다.".into(),
            after: None,
        }
    }

    fn receive(s: &mut Session, cursor: Option<usize>, now: u64) -> SuggestView {
        let p = s.begin_suggest(cursor, at(now), false).unwrap();
        finish(s, &p, &answer(&p), now + 5)
    }

    fn slice(s: &Session, [x, y]: [usize; 2]) -> String {
        let units: Vec<u16> = s.tracker.doc().encode_utf16().collect();
        String::from_utf16(&units[x..y]).unwrap()
    }

    /// 지금 글
    fn last(v: &SuggestionView) -> &VersionView {
        v.versions.last().unwrap()
    }

    /// 화면이 넣기를 눌렀을 때 하는 것: 자리 끝에 빈 줄과 글을 넣는다
    fn insert(s: &mut Session, v: &VersionView, ts: u64) {
        let text = format!("\n\n{}", v.text);
        let mut e = edit(ts, v.after.unwrap()[1], "", &text, Via::AiWrite);
        e.make = v.make;
        s.record(&[e], Some(at(ts + 5_000))).unwrap();
    }

    #[test]
    fn suggests_with_places_in_the_draft_and_forgets_what_is_dismissed() {
        let mut s = open(BODY, PURPOSE);
        assert!(view(&s).done.is_none());
        let p = s.begin_suggest(None, at(10), false).unwrap();
        let kinds: Vec<_> = p.req.materials.iter().map(|m| m.kind).collect();
        assert_eq!(kinds[..2], [MaterialKind::Purpose, MaterialKind::Missing]);
        assert_eq!(
            kinds.iter().filter(|k| **k == MaterialKind::Here).count(),
            1
        );
        assert!(p.req.materials.iter().all(|m| !m.text.contains("[[블록")));

        let v = finish(&mut s, &p, &answer(&p), 20);
        assert_eq!(v.done.as_ref().unwrap().model, "echo");
        assert_eq!(v.items.len(), 2, "근거 없는 것은 버렸다");
        let b = v
            .items
            .iter()
            .flat_map(|i| &last(i).basis)
            .find(|b| b.range.is_some())
            .expect("문단 근거");
        assert_eq!(slice(&s, b.range.unwrap()), b.text);

        // 치운 것은 치웠다고 알린다. 되돌릴 수 있다
        let first = v.items[0].clone();
        let spot = (first.event, first.index);
        s.dismiss_suggestion(spot, true, 30).unwrap();
        let off = |s: &Session| view(s).items.iter().map(|i| i.off).collect::<Vec<_>>();
        assert_eq!(off(&s), [true, false]);
        s.dismiss_suggestion(spot, false, 31).unwrap();
        assert_eq!(off(&s), [false, false]);
        s.dismiss_suggestion(spot, true, 32).unwrap();
        let v = view(&s);

        // 다시 받을 때 이미 낸 것을 알리고, 같은 것이 오면 버린다. 남은 것이 없는 답은 보던 것을 밀어내지 않는다
        let p = s.begin_suggest(None, at(40), false).unwrap();
        assert!(p.req.already.contains(&last(&first).what));
        assert_eq!(s.finish_suggest(&p, &answer(&p), 50).unwrap(), 0);
        assert_eq!(view(&s), v);

        // 새 답이 오면 넣지 않은 앞의 것은 지난 추천이다
        let before = v.items.clone();
        let p = s.begin_suggest(None, at(60), false).unwrap();
        let v = finish(&mut s, &p, &says(another(&p)), 70);
        assert_eq!(v.past, before);
        assert_eq!((v.done.as_ref().unwrap().at, v.newer), (70, None));

        // 화면이 앞의 묶음을 보고 있으면 그것을 그대로 두고, 새것이 온 때만 알린다
        let kept = s.suggest_view(Some(first.event)).unwrap();
        assert_eq!((&kept.items, kept.newer), (&before, Some(70)));
        assert_eq!((kept.done.unwrap().event, kept.past), (first.event, vec![]));
        let newest = v.done.as_ref().unwrap().event;
        assert_eq!(s.suggest_view(Some(newest)).unwrap(), v);
        assert_eq!(s.suggest_view(Some(999)).unwrap(), v, "없는 묶음이면 새것");
    }

    #[test]
    fn past_ones_stop_at_nine_still_open() {
        let mut s = open(BODY, PURPOSE);
        for k in 0..12 {
            let p = s.begin_suggest(None, at(k * 10), false).unwrap();
            let one = |n: u64| Suggestion {
                what: format!("{k}번 {n}째 쓸거리"),
                why: "비어 있습니다".into(),
                basis: vec![p.req.materials[0].clone()],
                text: format!("{k}번 {n}째 글이다."),
                after: None,
            };
            let mut r = says(one(0));
            r.as_mut().unwrap().answer.items.push(one(1));
            let v = finish(&mut s, &p, &r, k * 10 + 5);
            if k == 10 {
                // 치운 것은 수에 들지 않는다
                let of = v.items[0].clone();
                s.dismiss_suggestion((of.event, of.index), true, 106)
                    .unwrap();
            }
        }
        let past = view(&s).past;
        assert_eq!(past.iter().filter(|i| !i.off).count(), PAST);
        assert!(past[0].off && last(&past[0]).what.starts_with("10번 0째"));
        assert_eq!(past.len(), PAST + 1);
    }

    #[test]
    fn text_goes_into_the_draft_as_ai_and_comes_back_when_undone() {
        let mut s = open(BODY, PURPOSE);
        let item = receive(&mut s, None, 10).items.remove(0);
        let v = last(&item).clone();
        assert!(v.text.contains("987명이[확인 필요]"), "{}", v.text);
        assert!(!item.placed);
        let end = v.after.unwrap()[1];
        assert!(slice(&s, v.after.unwrap()).ends_with("오래 생각했다."));

        insert(&mut s, &v, 1_000);
        let made: Vec<_> = s.prov.spans().iter().filter_map(|p| p.make).collect();
        assert_eq!(made, [v.make.unwrap()], "확인된 AI 글로 남는다");
        assert!(!s.human_doc().contains("987명"));
        let now = view(&s);
        assert!(now.items[0].placed && !now.items[1].placed);

        // 넣은 것은 지난 추천에 다시 나오지 않는다
        let p = s.begin_suggest(None, at(7_000), false).unwrap();
        let next = finish(&mut s, &p, &says(another(&p)), 7_005);
        assert_eq!(next.past.len(), 1);
        assert_ne!(next.past[0].index, item.index);

        // 되돌리면 다시 넣을 수 있다
        let undo = edit(9_000, end, &format!("\n\n{}", v.text), "", Via::Undo);
        s.record(&[undo], Some(at(14_000))).unwrap();
        assert!(view(&s).past.contains(&item));
    }

    #[test]
    fn blanks_left_open_are_known_until_the_writer_fills_them() {
        let mut s = open(BODY, PURPOSE);
        let p = s.begin_suggest(None, at(10), false).unwrap();
        let blank = "[평상에서 들은 말]";
        let text = format!(
            "할머니는 {blank}이라고 했다[1]. 987명[확인 필요]이 [글](https://a.example/1)을 읽었다.\n\n\
             [1] [PDF] 숲, https://a.example/1"
        );
        let says = says(Suggestion {
            what: "평상에서 들은 말".into(),
            why: "비어 있습니다".into(),
            basis: vec![p.req.materials[0].clone()],
            text,
            after: p.req.materials.iter().rfind(|m| own(m)).cloned(),
        });
        let v = finish(&mut s, &p, &says, 20);
        assert!(s.open_blanks().unwrap().is_empty(), "아직 본문이 아니다");
        insert(&mut s, last(&v.items[0]), 1_000);
        assert_eq!(s.open_blanks().unwrap(), [blank]);

        let head = s.tracker.doc().split(blank).next().unwrap();
        let from = head.encode_utf16().count();
        s.record(&[edit(9_000, from, blank, "덥다", Via::Type)], None)
            .unwrap();
        assert!(s.open_blanks().unwrap().is_empty());
    }

    #[test]
    fn altered_text_is_not_taken_as_the_suggestion() {
        let mut s = open(BODY, PURPOSE);
        let mut v = last(&receive(&mut s, None, 10).items[0]).clone();
        v.text.push_str(" 화면이 몰래 바꾼 말.");
        insert(&mut s, &v, 1_000);
        assert!(s.prov.spans().iter().all(|p| p.make != v.make));
        assert!(!view(&s).items[0].placed);
    }

    #[test]
    fn rewriting_adds_a_version_and_keeps_the_old_one_on_failure() {
        let mut s = open(BODY, PURPOSE);
        let v = receive(&mut s, None, 10);
        let (item, other) = (v.items[0].clone(), v.items[1].clone());
        let old = last(&item).clone();
        let p = s
            .begin_rewrite((item.event, item.index, 0), "더 짧게", None, at(100))
            .unwrap();
        let r = p.req.rewrite.clone().unwrap();
        assert_eq!((&r.text, r.ask.as_str()), (&old.text, "더 짧게"));
        let same: Vec<_> = r
            .basis
            .iter()
            .map(|n| p.req.materials[n - 1].kind)
            .collect();
        assert_eq!(same, old.basis.iter().map(|b| b.kind).collect::<Vec<_>>());
        assert!(
            p.req.materials[r.after.unwrap() - 1]
                .text
                .starts_with("구청은")
        );

        let v = finish(&mut s, &p, &answer(&p), 110);
        assert_eq!(v.items[0].versions.len(), 2);
        assert_eq!(v.items[0].versions[0], old);
        let new = last(&v.items[0]).clone();
        assert!(
            new.text.contains("다시 쓴 추천 글(더 짧게)"),
            "{}",
            new.text
        );
        assert_ne!(new.make, old.make);
        assert_eq!(new.after, old.after);
        assert_eq!(v.items[1], other);
        assert!(v.past.is_empty());
        assert_eq!(v.done.unwrap().at, 15, "새로 받은 것이 아니다");

        // 실패하거나 쓸 수 없는 글이 오면 지금 글을 둔다. 보고 있던 글에서 고친다
        let spot = (item.event, item.index, 1);
        let p = s.begin_rewrite(spot, "", None, at(200)).unwrap();
        assert_eq!(p.req.rewrite.as_ref().unwrap().text, new.text);
        s.finish_suggest(&p, &Err(BrainError::Refused), 210)
            .unwrap_err();
        let empty = Suggestion {
            what: new.what.clone(),
            why: new.why.clone(),
            basis: vec![p.req.materials[0].clone()],
            text: String::new(),
            after: None,
        };
        let e = s.finish_suggest(&p, &says(empty), 220).unwrap_err();
        assert!(e.contains("앞의 글은 그대로"), "{e}");
        assert_eq!(view(&s).items[0].versions, [old, new]);
        for gone in [(item.event, 9, 0), (item.event, item.index, 2)] {
            assert!(s.begin_rewrite(gone, "", None, at(230)).is_err());
        }

        // 앞의 글을 넣어도 이 추천은 넣은 것이다
        let first = view(&s).items[0].versions[0].clone();
        insert(&mut s, &first, 1_000);
        assert!(view(&s).items[0].placed);
    }

    #[test]
    fn rewriting_survives_a_changed_draft_and_faded_sources() {
        let mut s = open(BODY, PURPOSE);
        let m = |kind, text: &str| Material {
            kind,
            title: String::new(),
            text: text.into(),
            card: None,
            at: None,
            prev: None,
            end: None,
        };
        let here = "그해 여름 골목은 유난히 더웠다. 나무가 없어서 그랬을 것이다. 저녁이면 할머니들이 앉아 있던 평상도 함께 사라졌다.";
        let p = s.begin_suggest(None, at(10), false).unwrap();
        let says = says(Suggestion {
            what: "그늘과 기온 측정값".into(),
            why: "비어 있습니다".into(),
            basis: vec![
                m(MaterialKind::Paragraph, here),
                m(MaterialKind::Card, "그늘은 2.3도 낮았다"),
            ],
            text: "그늘은 2.3도 낮았다.".into(),
            after: Some(m(MaterialKind::Here, here)),
        });
        let item = finish(&mut s, &p, &says, 20).items[0].clone();
        let spot = (item.event, item.index, 0);
        let end = last(&item).after.unwrap();
        assert_eq!(slice(&s, end), here);

        // 그 문단 뒤에 이어 쓰면 같은 문단이다. 새 문장 뒤에 넣는다
        let more = " 이어서 쓴 문장이다.";
        s.record(&[edit(100, end[1], "", more, Via::Type)], None)
            .unwrap();
        let v = last(&view(&s).items[0]).clone();
        assert!(slice(&s, v.after.unwrap()).ends_with(more));
        let p = s.begin_rewrite(spot, "", None, at(200)).unwrap();
        let r = p.req.rewrite.unwrap();
        assert_eq!(r.after, Some(r.basis[0]));
        assert_eq!(
            p.req.materials[r.basis[1] - 1].text,
            "그늘은 2.3도 낮았다",
            "이제 재료에 없는 자료는 그때 것을 더한다"
        );

        // 첫머리를 고쳐 쓰면 자리를 모른다. 그래도 다시 쓸 수 있다
        let from = v.after.unwrap()[0];
        s.record(&[edit(300, from, "그해 여름", "지난여름", Via::Type)], None)
            .unwrap();
        let v = last(&view(&s).items[0]).clone();
        assert_eq!((v.after, v.basis[0].range), (None, None));
        let p = s.begin_rewrite(spot, "", None, at(400)).unwrap();
        let r = p.req.rewrite.unwrap();
        assert_eq!((r.after, r.basis.len()), (None, 1));
    }

    /// 두뇌가 머무는 문단 뒤에 이을 글 하나를 냈다
    fn receive_here(s: &mut Session, cursor: usize) -> VersionView {
        let p = s.begin_suggest(Some(cursor), at(10), false).unwrap();
        let mut m = p.req.materials.iter();
        let here = m.find(|m| m.kind == MaterialKind::Here).cloned().unwrap();
        let says = says(Suggestion {
            what: "평상에서 들은 말".into(),
            why: "비어 있습니다".into(),
            basis: vec![here.clone()],
            text: "추천한 글이다. 여기에 놓인다.".into(),
            after: Some(here),
        });
        last(&finish(s, &p, &says, 20).items[0]).clone()
    }

    #[test]
    fn short_or_repeated_paragraphs_are_told_apart_by_where_they_are() {
        let len = |t: &str| t.encode_utf16().count();
        // 앞의 문단이 같은 낱말을 품거나, 같은 말로 시작하거나, 글자까지 같다
        for (front, short) in [
            ("성급한 결론을 내리지 않으려고 오래 걸었다.", "결론"),
            ("나는 작년 봄에 이 동네로 왔다.", "나는"),
            ("\"그래.\"", "\"그래.\""),
            ("그 까닭을 오래 생각했다.", "……"),
        ] {
            let head = format!("{front}\n\n둘째 문단은 골목의 여름을 적었다.\n\n");
            let mut s = open(&format!("{head}{short}\n\n{front}"), PURPOSE);
            let end = len(&head) + len(short);
            let v = receive_here(&mut s, end + 1);
            assert_eq!(v.after, Some([len(&head), end]), "{short}");
            assert_eq!(v.tail, short);
            // 앞에 새 문단이 들어와도 그 문단이다. 이어 쓰면 그 끝이다
            let more = edit(100, end, "", " 이어 쓴다", Via::Type);
            let above = edit(200, 0, "", "맨 앞에 쓴 문단이다.\n\n", Via::Type);
            s.record(&[more, above], None).unwrap();
            let v = last(&view(&s).items[0]).clone();
            assert_eq!(slice(&s, v.after.unwrap()), format!("{short} 이어 쓴다"));
        }
    }

    #[test]
    fn a_place_that_is_lost_is_not_guessed() {
        // 줄만 바꿔 쓴 글이 길어져 줄이 문단이 되었다: 그때 문단의 끝을 모른다
        let lines: Vec<String> = (0..11)
            .map(|i| {
                format!(
                    "{i}번째 줄이다. 골목과 나무와 더위와 사람을 생각나는 대로 적어 두고 고친다."
                )
            })
            .collect();
        let doc = lines.join("\n");
        let mut s = open(&doc, PURPOSE);
        let end = doc.encode_utf16().count();
        assert_eq!(receive_here(&mut s, end).after, Some([0, end]));
        let more = format!("\n{}", "새 줄에서 이어 쓴다. ".repeat(12));
        s.record(&[edit(100, end, "", &more, Via::Type)], None)
            .unwrap();
        let v = last(&view(&s).items[0]).clone();
        assert_eq!((v.after, v.tail.as_str()), (None, ""));
    }

    #[test]
    fn a_paragraph_early_in_a_long_draft_is_sent_with_its_neighbours() {
        let doc: Vec<String> = (0..200)
            .map(|i| format!("{i}번 문단이다. 골목과 나무와 더위를 적는다."))
            .collect();
        let cursor = doc[..50].join("\n\n").encode_utf16().count() + 5;
        let mut s = open(&doc.join("\n\n"), PURPOSE);
        let p = s.begin_suggest(Some(cursor), at(1), false).unwrap();
        let own: Vec<_> = p.req.materials.iter().filter(|m| own(m)).collect();
        assert_eq!(own.len(), PARAGRAPHS + 2 * NEAR + 1);
        assert_eq!(
            (own[NEAR].kind, own[NEAR].at),
            (MaterialKind::Here, Some(50))
        );
        assert_eq!(own.last().unwrap().at, Some(199));

        // 자리는 번호가 아니라 몇째 문단인가로 잇는다: 그 앞뒤를 보내지 않는 다시 쓰기에서도 그 문단이다
        let says = says(Suggestion {
            after: Some(own[0].clone()),
            ..another(&p)
        });
        let item = finish(&mut s, &p, &says, 20).items.remove(0);
        let v = last(&item);
        assert!(slice(&s, v.after.unwrap()).starts_with("48번"));
        let spot = (item.event, item.index, 0);
        let p = s.begin_rewrite(spot, "", None, at(30)).unwrap();
        let after = p.req.rewrite.unwrap().after.unwrap();
        assert!(p.req.materials[after - 1].text.starts_with("48번"));
    }

    #[test]
    fn text_that_was_rewritten_and_then_removed_can_be_placed_again() {
        let mine = "나는 그날 평상 옆에 서서 오래도록 하늘만 올려다보았고 아무 말도 하지 않았다.";
        let mut s = open(BODY, PURPOSE);
        let v = last(&receive(&mut s, None, 10).items[0]).clone();
        let start = v.after.unwrap()[1] + 2;
        let placed = |s: &Session| view(s).items[0].placed;
        let mut now = 10_000;
        let mut change = |s: &mut Session, pos: usize, del: &str, ins: &str| {
            now += 10_000;
            let e = edit(now, pos, del, ins, Via::Type);
            s.record(&[e], Some(at(now + 5_000))).unwrap();
        };
        insert(&mut s, &v, 1_000);
        // 앞의 몇 자만 두고 새로 쓴 뒤 그것마저 고쳤다: 아직 넣은 것이다
        let (few, rest) = v.text.split_at(v.text.char_indices().nth(8).unwrap().0);
        change(&mut s, start + 8, rest, mine);
        change(&mut s, start, few, "그랬다. ");
        assert!(placed(&s));
        // 모두 지웠다(앞의 빈 줄은 남았다)
        change(&mut s, start, &format!("그랬다. {mine}"), "");
        assert!(!placed(&s));
    }

    #[test]
    fn failures_in_a_row_do_not_push_out_what_was_written() {
        let mut s = open(BODY, PURPOSE);
        let items = receive(&mut s, None, 10).items;
        for k in 0..30 {
            let p = s.begin_suggest(None, at(100 + k), true).unwrap();
            s.finish_suggest(&p, &Err(BrainError::Refused), 200 + k)
                .unwrap_err();
        }
        assert_eq!(view(&s).items, items);
    }

    #[test]
    fn cursor_decides_where_the_writer_is() {
        let here = |doc: &str, cursor: usize| {
            let mut s = open(doc, PURPOSE);
            let p = s.begin_suggest(Some(cursor), at(1), false).unwrap();
            let mut m = p.req.materials.into_iter();
            m.find(|m| m.kind == MaterialKind::Here).map(|m| m.text)
        };
        assert!(here(BODY, 3).unwrap().starts_with("우리 동네"));
        let end = BODY.encode_utf16().count();
        assert!(
            here(BODY, end).unwrap().starts_with("구청은"),
            "블록 자리와 빈 줄은 건너뛴다"
        );
        let doc = format!("[[블록 1]]\n\n{BODY}");
        assert!(here(&doc, 0).unwrap().starts_with("우리 동네"), "글 맨 위");
        // 소제목 아래 빈 줄이면 그 소제목이다. 뒤쪽 문단에 같은 낱말이 있어도
        let doc = "들어가며\n\n나무가 베인 뒤로 골목은 조용해졌다.\n\n배경\n\n\n\n구청은 이 일의 배경을 이렇게 말했다.";
        let under = doc[..doc.find("배경").unwrap()].encode_utf16().count() + 4;
        assert_eq!(here(doc, under).unwrap(), "배경");

        // 빈 줄 없이 줄만 바꿔 쓴 긴 글: 줄이 문단이다
        let lines: Vec<String> = (0..30)
            .map(|i| format!("{i}번째 줄이다. 골목과 나무와 더위를 생각나는 대로 적어 둔다."))
            .collect();
        let doc = lines.join("\n");
        let at_12 = lines[..12].join("\n").encode_utf16().count() + 4;
        assert_eq!(here(&doc, at_12).unwrap(), lines[12]);
    }

    #[test]
    fn without_a_cursor_the_writer_is_where_they_last_wrote() {
        let mut s = open(BODY, PURPOSE);
        let here = |s: &mut Session| {
            let p = s.begin_suggest(None, at(1), true).unwrap();
            let mut m = p.req.materials.into_iter();
            m.find(|m| m.kind == MaterialKind::Here).unwrap().text
        };
        let end_of = |s: &Session, part: &str| {
            let doc = s.tracker.doc();
            let from = doc.find(part).unwrap();
            let len = doc[from..].find("\n\n").unwrap();
            doc[..from + len].encode_utf16().count()
        };
        assert!(here(&mut s).starts_with("구청은"), "아직 안 썼다");

        // 첫 문단에서 길게 썼다 지운 다음 가운데 문단으로 갔다
        let (tried, wrote) = (" 나는 그 나무를 오래 좋아했다.", " 나는 그늘이 그리웠다.");
        let first = end_of(&s, "우리 동네");
        let e = [
            edit(10, first, "", tried, Via::Type),
            edit(20, first, tried, "", Via::Delete),
        ];
        s.record(&e, Some(at(5_000))).unwrap();
        assert!(here(&mut s).starts_with("우리 동네"));
        let second = end_of(&s, "그해 여름");
        s.record(
            &[edit(9_000, second, "", wrote, Via::Type)],
            Some(at(14_000)),
        )
        .unwrap();
        assert!(here(&mut s).starts_with("그해 여름"));
    }

    #[test]
    fn records_from_before_there_was_text_still_open_and_can_be_written() {
        let mut s = open(BODY, PURPOSE);
        let old = r#"{"suggest":1,"brain":"mock","model":"echo","chars":10,"cards":0,"dropped":[],
            "items":[{"what":"그늘과 기온","why":"비어 있다","basis":[{"kind":"here","title":"","text":"그해 여름 골목은 유난히 더웠다."}]}]}"#;
        s.store.append_event(5, kind::SUGGESTED, old).unwrap();
        let item = view(&s).items.remove(0);
        let v = last(&item);
        assert_eq!((v.text.as_str(), v.make, v.after), ("", None, None));
        assert!(v.basis[0].range.is_some());
        let p = s
            .begin_rewrite((item.event, 0, 0), "", None, at(10))
            .unwrap();
        let v = finish(&mut s, &p, &answer(&p), 20);
        let v = last(&v.items[0]);
        assert!(v.make.is_some() && !v.text.is_empty());
    }

    /// 저절로 부를 때는 가져온 지난 대화가 나가지 않는다. 누르면 나간다
    #[test]
    fn past_talk_is_sent_only_when_asked() {
        use yeobaek_library::claude_code::Speaker;
        use yeobaek_library::search::{Hit, HitKind};
        let hit = |kind, text: &str, locator: &str| Hit {
            kind,
            title: "느티나무".into(),
            locator: locator.into(),
            page: None,
            at_ms: None,
            speaker: (kind == HitKind::Session).then_some(Speaker::User),
            text: text.into(),
            snippet: text.into(),
            score: 1,
        };
        let mut s = open(BODY, PURPOSE);
        let ask = crate::library::LibraryAsk {
            terms: vec!["느티나무".into(), "주차장".into()],
            anchor: String::new(),
            reason: json!({}),
        };
        let carded = [
            hit(
                HitKind::Session,
                "느티나무 주차장 회사카드",
                "세션/claude-code/a/1.jsonl#u1",
            ),
            hit(HitKind::Material, "느티나무 주차장 자료카드", "자료/a.pdf"),
        ];
        assert_eq!(s.add_library_cards(&ask, &carded, 1).unwrap(), 2);
        // 대화가 앞을 차지해도 자료는 간다
        let mut hits: Vec<Hit> = (0..CONTEXT_HITS)
            .map(|i| {
                hit(
                    HitKind::Session,
                    "회사구절",
                    &format!("세션/claude-code/a/1.jsonl#m{i}"),
                )
            })
            .collect();
        hits.push(hit(HitKind::Writing, "내글구절", "글/나/본문.txt"));
        s.set_library(hits);
        let sent = |s: &mut Session, auto| {
            let p = s.begin_suggest(None, at(10), auto).unwrap();
            serde_json::to_string(&p.req.materials).unwrap()
        };
        let by_itself = sent(&mut s, true);
        assert!(!by_itself.contains("회사"), "{by_itself}");
        assert!(by_itself.contains("자료카드") && by_itself.contains("내글구절"));
        let asked = sent(&mut s, false);
        assert!(asked.contains("회사카드") && asked.contains("회사구절"));

        // 검토도 저절로 돈다
        s.reviewing = true;
        let p = s.take_review(at(20), None, true).unwrap().unwrap();
        let context = serde_json::to_string(&p.req.context).unwrap();
        assert!(
            !context.contains("회사") && !context.contains("세션/"),
            "{context}"
        );
        assert!(context.contains("자료/a.pdf") && context.contains("내글구절"));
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
        s.finish_suggest(&p, &answer(&p), 2).unwrap();

        let later = SUGGEST_GAP_MS + 10;
        assert!(
            s.take_suggest(at(later), None).unwrap().is_none(),
            "그대로다"
        );
        // 빗나간 예측의 카드가 "모은 것"에 나온 것은 새 자료가 아니다
        let id = s.store.add_prediction(&Default::default()).unwrap();
        assert!(s.store.resolve_prediction(id, "missed", 3).unwrap());
        let card = |id: &str, reason: serde_json::Value| yeobaek_store::CardRow {
            id: id.into(),
            kind: "related".into(),
            status: "new".into(),
            sources: "[]".into(),
            trigger_reason: reason.to_string(),
            ..Default::default()
        };
        s.store
            .add_card(&card("missed", serde_json::json!({ "predict": id })))
            .unwrap();
        assert_eq!(s.cards().unwrap().len(), 1);
        assert!(s.take_suggest(at(later), None).unwrap().is_none());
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
        receive(&mut s, None, 15);
        let p = s.begin_suggest(None, at(30), false).unwrap();
        s.finish_suggest(&p, &Err(BrainError::Refused), 40)
            .unwrap_err();
        assert_eq!(view(&s).done.unwrap().at, 20);

        let mut s = open("짧다.", "");
        assert!(view(&s).short.is_some());
        // 글 종류만 골라서는 무엇을 쓸지 아직 모른다
        assert!(view(&open("", "## 글 종류\n\n소설\n")).short.is_some());
        assert!(s.begin_suggest(None, at(1), false).is_err());
        assert!(s.take_suggest(at(1), None).unwrap().is_none());
    }
}
