//! 쓸거리 추천: 가운데 칸 "추천 글". 무엇을 쓸지, 왜 그런지, 그 대목을 써 본 글, 근거를 보여준다.
//!
//! - 두 길로 돈다. 사용자가 누르면 써줘 두뇌로 바로. "멈추면 저절로"가 켜져 있으면 입력이 멈췄을 때 자동 수집 두뇌와
//!   그 하루 한도로([`Session::take_suggest`]: 10분에 한 번까지, 그사이 글이나 모은 자료가 늘었을 때만).
//! - 추천 글은 본문이 아니다. 써줘의 미리보기처럼 글마다 요청 번호(`make`·`made` 이벤트)를 받고, 사용자가 넣기를 누르면
//!   화면이 그 번호로 넣는다. [`Session::record`]가 글자까지 같은지 확인하고 작성 출처에 AI로 남긴다.
//! - 다시 쓰기([`Session::begin_rewrite`])는 추천 하나의 글만 바꾼다. 앞의 글도 기록에 남는다.
//! - 재료는 앱이 고르고 번호를 붙인다. 사용자가 머무는 문단은 커서나 망설인 흔적으로 앱이 고르고, 두뇌에는 "지금 머무는 곳"이라고만
//!   알린다. 지운 글과 타이밍은 가지 않는다.
//! - 요청은 `suggest`, 답은 `suggested`, 다시 쓴 답은 `suggest_text`, 치운 것은 `suggest_off` 이벤트에 남는다. 화면은 마지막으로
//!   성공한 답과, 그 앞의 답에서 넣지도 치우지도 않은 것(지난 추천)을 보여준다.
//! - 문단 근거와 넣을 자리는 볼 때마다 지금 본문에서 다시 찾는다.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::json;
use yeobaek_brain::BrainError;
use yeobaek_brain::proxy::Routed;
use yeobaek_brain::reading::find_quote;
use yeobaek_brain::suggest::{
    CardRef, Material, MaterialKind, Rewrite, SuggestRequest, Suggestion, Suggestions,
};
use yeobaek_core::card::CardStatus;
use yeobaek_core::now::purpose_fit;
use yeobaek_core::text::{char_len, one_line, paragraphs};
use yeobaek_store::kind;

use crate::block::{marker_id, without_markers};
use crate::session::{Clock, Session, err};
use crate::talk::byte_of_utf16;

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
/// 지금 머무는 문단은 추천 글이 그 끝에 이어지므로 더 길게
const HERE_CHARS: usize = 1_500;
const BRIEF_CHARS: usize = 80;
const ALREADY: usize = 20;
/// 화면과 기록에 남기는 근거의 길이
const BASIS_CHARS: usize = 160;
/// 보여 주는 지난 추천의 수
const PAST: usize = 9;
/// "이렇게 고쳐 줘"의 길이
const ASK_CHARS: usize = 500;

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct SuggestView {
    /// 마지막으로 성공한 추천(없으면 아직 받지 않음)
    pub done: Option<SuggestDone>,
    pub items: Vec<SuggestionView>,
    /// 앞의 답에서 넣지도 치우지도 않은 추천, 새것부터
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
    pub at: u64,
    pub model: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SuggestionView {
    /// `suggested` 이벤트 번호와 그 안의 차례. 치우거나 다시 쓸 때 쓴다
    pub event: i64,
    pub index: usize,
    /// 이 추천의 글이 지금 본문에 있다(되돌리면 다시 거짓이 된다)
    pub placed: bool,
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

/// 추천 하나의 자리(`suggest_off` 이벤트의 꼴이기도 하다)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
struct Spot {
    event: i64,
    index: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Kept {
    #[serde(flatten)]
    s: Suggestion,
    /// 추천 글의 요청 번호(make 이벤트)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    make: Option<i64>,
}

/// suggested 이벤트. 실패면 `why`만 있다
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

/// suggest_text 이벤트. 실패면 `why`만 있다
#[derive(Serialize, Deserialize)]
struct Rewritten {
    suggest: i64,
    brain: String,
    model: String,
    #[serde(flatten)]
    of: Spot,
    item: Kept,
}

fn cut(s: &str, n: usize) -> String {
    let s = one_line(s);
    if char_len(&s) <= n {
        return s;
    }
    format!("{}…", s.chars().take(n).collect::<String>())
}

/// 본문 문단. 빈 줄 없이 줄만 바꿔 쓴 긴 글이면 줄이 문단이다
fn pieces(doc: &str) -> Vec<String> {
    paragraphs(doc)
        .into_iter()
        .flat_map(|p| {
            if char_len(&p) <= FULL_CHARS || !p.contains('\n') {
                return vec![p];
            }
            p.lines()
                .filter(|l| !l.trim().is_empty())
                .map(String::from)
                .collect()
        })
        .collect()
}

/// 커서가 있는 줄. 빈 줄이나 블록 자리면 그 위에서 가장 가까운 글
fn line_at(doc: &str, cursor: usize) -> Option<&str> {
    let at = byte_of_utf16(doc, cursor);
    let end = doc[at..].find('\n').map_or(doc.len(), |i| at + i);
    doc[..end]
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty() && marker_id(l).is_none())
}

fn own(m: &Material) -> bool {
    matches!(m.kind, MaterialKind::Paragraph | MaterialKind::Here)
}

/// 기록에 남은(짧게 자른) 글이 지금 글과 같은 문단인가. 뒤에 더 쓴 것은 같은 문단이다
fn continues(now: &str, old: &str) -> bool {
    let head = old.trim_end_matches('…');
    now.starts_with(head)
        || now
            .strip_suffix('…')
            .is_some_and(|cut| !cut.is_empty() && head.starts_with(cut))
}

/// 기록에 남은 재료가 지금 재료의 몇 번인가. 고쳐 써서 없어진 문단이면 없음, 다른 재료면 끝에 더한다
fn number(materials: &mut Vec<Material>, old: &Material) -> Option<usize> {
    let found = materials.iter().position(|m| {
        (m.kind == old.kind || own(m) && own(old))
            && m.title == old.title
            && continues(&m.text, &old.text)
    });
    if let Some(i) = found {
        return Some(i + 1);
    }
    if own(old) {
        return None;
    }
    materials.push(old.clone());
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

/// 본문의 그 글이 있는 자리(UTF-16)
fn place(doc: &str, quote: &str) -> Option<[usize; 2]> {
    let (a, z) = find_quote(doc, quote)?;
    let from = doc[..a].encode_utf16().count();
    Some([from, from + doc[a..z].encode_utf16().count()])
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
    fn human_chars(&self) -> usize {
        char_len(&one_line(&self.human_doc()))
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
        self.begin_suggest(None, clock, true).map(Some)
    }

    /// 재료를 모아 요청을 만든다. 요청에는 무엇을 몇 개 보냈는지만 남긴다(본문은 이미 편집 이벤트에 있다).
    /// `cursor`는 편집기 위치(UTF-16). 모르면 망설인 흔적으로 머무는 곳을 고른다
    pub fn begin_suggest(
        &mut self,
        cursor: Option<usize>,
        clock: Clock,
        auto: bool,
    ) -> Result<PendingSuggest, String> {
        self.can_suggest()?;
        let materials = self.materials(cursor, clock)?;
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
        let mut materials = self.materials(cursor, clock)?;
        let mut basis: Vec<usize> = Vec::new();
        for b in &old.basis {
            basis.extend(number(&mut materials, b));
        }
        if basis.is_empty() {
            // 근거로 삼은 문단을 모두 고쳐 썼다: 그때의 글로 다시 쓴다
            materials.extend(old.basis.first().cloned());
            basis.push(materials.len());
        }
        let after = old.after.as_ref().and_then(|a| number(&mut materials, a));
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
            cards: self.cards()?.len(),
        })
    }

    fn materials(&self, cursor: Option<usize>, clock: Clock) -> Result<Vec<Material>, String> {
        let m = |kind, title: &str, text: String| Material {
            kind,
            title: title.into(),
            text,
            card: None,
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
        let all = pieces(&doc);
        let anchor = match cursor.and_then(|c| line_at(self.tracker.doc(), c)) {
            Some(line) => line.to_string(),
            None => self.anchor(&self.now(clock)?),
        };
        let anchor = anchor.trim();
        // 같은 문장이 여러 곳이면 마지막 것 하나만 "지금 머무는 곳"
        let here = (!anchor.is_empty())
            .then(|| all.iter().rposition(|p| p.contains(anchor)))
            .flatten();
        let skip = all.len().saturating_sub(PARAGRAPHS);
        for (i, p) in all.iter().enumerate().skip(skip) {
            let (kind, max) = if here == Some(i) {
                (MaterialKind::Here, HERE_CHARS)
            } else if i + FULL_PARAGRAPHS >= all.len() {
                (MaterialKind::Paragraph, FULL_CHARS)
            } else {
                (MaterialKind::Paragraph, BRIEF_CHARS)
            };
            out.push(m(kind, "", cut(p, max)));
        }
        for c in self
            .cards()?
            .into_iter()
            .filter(|c| !matches!(c.status, CardStatus::Bad | CardStatus::Faded))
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
            });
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
        let kind = match p.of {
            Some(_) => kind::SUGGEST_TEXT,
            None => kind::SUGGESTED,
        };
        let failed = |s: &Self, why: String| -> Result<SuggestView, String> {
            let data = json!({ "suggest": p.id, "why": why }).to_string();
            s.store.append_event(at_ms, kind, &data).map_err(err)?;
            Err(why)
        };
        let r = match result {
            Ok(r) => r,
            Err(e) => return failed(self, e.to_string()),
        };
        if let Some(day) = day {
            self.count_usage(day, r, &r.answer.usage);
        }
        let usable = |s: &Suggestion| p.of.is_none() || !s.text.is_empty();
        if p.of.is_some() && !r.answer.items.iter().any(usable) {
            let why = "다시 쓴 글을 쓸 수 없어 버렸습니다(본문을 되풀이했거나 너무 길었습니다). 앞의 글은 그대로 있습니다";
            return failed(self, why.into());
        }
        let mut items = Vec::new();
        for s in r.answer.items.iter().filter(|s| usable(s)) {
            items.push(self.keep_suggestion(p.id, s, r, at_ms)?);
        }
        let (brain, model) = (r.brain.clone(), r.model.clone());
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
        self.store.append_event(at_ms, kind, &data).map_err(err)?;
        self.suggest_view()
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
        let id = self
            .store
            .append_event(at_ms, kind::MAKE, &asked.to_string())
            .map_err(err)?;
        let made =
            json!({ "make": id, "model": format!("{}/{}", r.brain, r.model), "text": s.text });
        self.store
            .append_event(at_ms, kind::MADE, &made.to_string())
            .map_err(err)?;
        self.previews.insert(id, s.text.clone());
        Ok(Kept { s, make: Some(id) })
    }

    /// 추천 하나를 치운다. 다시 추천하지 않는다
    pub fn dismiss_suggestion(
        &mut self,
        event: i64,
        index: usize,
        at_ms: u64,
    ) -> Result<SuggestView, String> {
        let off = serde_json::to_string(&Spot { event, index }).map_err(|e| e.to_string())?;
        self.store
            .append_event(at_ms, kind::SUGGEST_OFF, &off)
            .map_err(err)?;
        self.suggest_view()
    }

    pub fn suggest_view(&self) -> Result<SuggestView, String> {
        let short = self.too_short();
        let mut all = self.suggested()?;
        let Some((event, at, last)) = all.pop() else {
            return Ok(SuggestView {
                short,
                ..Default::default()
            });
        };
        let off: HashSet<Spot> = self
            .store
            .recent_events(&[kind::SUGGEST_OFF], 200)
            .map_err(err)?
            .into_iter()
            .filter_map(|e| serde_json::from_str(&e.data).ok())
            .collect();
        let mut again = self.rewritten()?;
        let pieces = pieces(&without_markers(self.tracker.doc()));
        let mut views = |event: i64, items: Vec<Kept>| -> Result<Vec<SuggestionView>, String> {
            let mut out = Vec::new();
            for (index, k) in items.into_iter().enumerate() {
                let spot = Spot { event, index };
                if !off.contains(&spot) {
                    let mut versions = vec![k];
                    versions.extend(again.remove(&spot).unwrap_or_default());
                    out.push(self.suggestion_view(spot, versions, &pieces)?);
                }
            }
            Ok(out)
        };
        let items = views(event, last.items)?;
        let mut past = Vec::new();
        for (event, _, s) in all.into_iter().rev() {
            past.extend(views(event, s.items)?.into_iter().filter(|v| !v.placed));
        }
        past.truncate(PAST);
        Ok(SuggestView {
            done: Some(SuggestDone {
                at,
                model: last.model,
            }),
            items,
            past,
            short,
            ..Default::default()
        })
    }

    fn suggestion_view(
        &self,
        spot: Spot,
        versions: Vec<Kept>,
        pieces: &[String],
    ) -> Result<SuggestionView, String> {
        let doc = self.tracker.doc();
        let mut placed = false;
        for make in versions.iter().filter_map(|k| k.make) {
            placed |= self.placed(make)?;
        }
        let view = |Kept { s, make }: Kept| VersionView {
            what: s.what,
            why: s.why,
            text: s.text,
            make,
            // 기록에는 앞머리만 있다. 지금 문단의 끝까지 찾아 그 뒤에 넣는다
            after: s.after.and_then(|a| {
                let whole = pieces.iter().find(|p| continues(&one_line(p), &a.text));
                place(doc, whole.map_or(a.text.trim_end_matches('…'), |p| p))
            }),
            basis: s.basis.into_iter().map(|b| located(doc, b)).collect(),
        };
        Ok(SuggestionView {
            event: spot.event,
            index: spot.index,
            placed,
            versions: versions.into_iter().map(view).collect(),
        })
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

    /// 그 요청의 글이 본문에 있나. 넣은 뒤 많이 고쳐 써서 사람 글이 된 것도 넣은 것이다
    fn placed(&self, make: i64) -> Result<bool, String> {
        if self.prov.spans().iter().any(|s| s.make == Some(make)) {
            return Ok(true);
        }
        let rewritten = self
            .store
            .event_by(kind::AI_REWRITTEN, "make", make)
            .map_err(err)?;
        Ok(rewritten.is_some())
    }
}

fn located(doc: &str, b: Material) -> BasisView {
    let range = own(&b)
        .then(|| place(doc, b.text.trim_end_matches('…')))
        .flatten();
    BasisView {
        kind: b.kind,
        title: b.title,
        text: b.text,
        range,
        card: b.card.map(|c| c.id),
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
    const PURPOSE: &str = "# 목적\n\n## 한 문장으로\n\n도시의 큰 나무를 지키는 일은 더위를 견디는 가장 싼 방법이다\n\n## 다루지 않을 것\n\n\n";
    const DAY: &str = "2026-12-23";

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

    fn receive(s: &mut Session, cursor: Option<usize>, now: u64) -> SuggestView {
        let p = s.begin_suggest(cursor, at(now), false).unwrap();
        let r = answer(&p);
        s.finish_suggest(&p, &r, Some(DAY), now + 5).unwrap()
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
        assert!(s.suggest_view().unwrap().done.is_none());
        let p = s.begin_suggest(None, at(10), false).unwrap();
        let kinds: Vec<_> = p.req.materials.iter().map(|m| m.kind).collect();
        assert_eq!(kinds[..2], [MaterialKind::Purpose, MaterialKind::Missing]);
        assert_eq!(
            kinds.iter().filter(|k| **k == MaterialKind::Here).count(),
            1
        );
        assert!(p.req.materials.iter().all(|m| !m.text.contains("[[블록")));

        let v = s.finish_suggest(&p, &answer(&p), Some(DAY), 20).unwrap();
        assert_eq!(v.done.as_ref().unwrap().model, "echo");
        assert_eq!(v.items.len(), 2, "근거 없는 것은 버렸다");
        let b = v
            .items
            .iter()
            .flat_map(|i| &last(i).basis)
            .find(|b| b.range.is_some())
            .expect("문단 근거");
        assert_eq!(slice(&s, b.range.unwrap()), b.text);
        assert_eq!(s.store.usage_on(DAY).unwrap().len(), 1);

        let first = v.items[0].clone();
        let v = s.dismiss_suggestion(first.event, first.index, 30).unwrap();
        assert_eq!(v.items.len(), 1);

        // 다시 받을 때 이미 낸 것을 알리고, 같은 것이 오면 버린다. 화면은 새 답이고 넣지 않은 앞의 것은 지난 추천이다
        let p = s.begin_suggest(None, at(40), false).unwrap();
        assert!(p.req.already.contains(&last(&first).what));
        let left = v.items[0].clone();
        let v = s.finish_suggest(&p, &answer(&p), Some(DAY), 50).unwrap();
        assert!(v.items.iter().all(|i| last(i).what != last(&first).what));
        assert_eq!(v.past, [left]);
        assert_eq!(v.done.unwrap().at, 50);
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
        let now = s.suggest_view().unwrap();
        assert!(now.items[0].placed && !now.items[1].placed);

        // 넣은 것은 지난 추천에 다시 나오지 않는다
        let next = receive(&mut s, None, 7_000);
        assert_eq!(next.past.len(), 1);
        assert_ne!(next.past[0].index, item.index);

        // 되돌리면 다시 넣을 수 있다
        let undo = edit(9_000, end, &format!("\n\n{}", v.text), "", Via::Undo);
        s.record(&[undo], Some(at(14_000))).unwrap();
        assert!(s.suggest_view().unwrap().past.contains(&item));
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
        let v = s.finish_suggest(&p, &says, None, 20).unwrap();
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
        assert!(!s.suggest_view().unwrap().items[0].placed);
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

        let v = s.finish_suggest(&p, &answer(&p), Some(DAY), 110).unwrap();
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
        s.finish_suggest(&p, &Err(BrainError::Refused), None, 210)
            .unwrap_err();
        let empty = Suggestion {
            what: new.what.clone(),
            why: new.why.clone(),
            basis: vec![p.req.materials[0].clone()],
            text: String::new(),
            after: None,
        };
        let e = s.finish_suggest(&p, &says(empty), None, 220).unwrap_err();
        assert!(e.contains("앞의 글은 그대로"), "{e}");
        assert_eq!(s.suggest_view().unwrap().items[0].versions, [old, new]);
        for gone in [(item.event, 9, 0), (item.event, item.index, 2)] {
            assert!(s.begin_rewrite(gone, "", None, at(230)).is_err());
        }

        // 앞의 글을 넣어도 이 추천은 넣은 것이다
        let first = s.suggest_view().unwrap().items[0].versions[0].clone();
        insert(&mut s, &first, 1_000);
        assert!(s.suggest_view().unwrap().items[0].placed);
    }

    #[test]
    fn rewriting_survives_a_changed_draft_and_faded_sources() {
        let mut s = open(BODY, PURPOSE);
        let m = |kind, text: &str| Material {
            kind,
            title: String::new(),
            text: text.into(),
            card: None,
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
        let item = s.finish_suggest(&p, &says, None, 20).unwrap().items[0].clone();
        let spot = (item.event, item.index, 0);
        let end = last(&item).after.unwrap();
        assert_eq!(slice(&s, end), here);

        // 그 문단 뒤에 이어 쓰면 같은 문단이다. 새 문장 뒤에 넣는다
        let more = " 이어서 쓴 문장이다.";
        s.record(&[edit(100, end[1], "", more, Via::Type)], None)
            .unwrap();
        let v = last(&s.suggest_view().unwrap().items[0]).clone();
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
        let v = last(&s.suggest_view().unwrap().items[0]).clone();
        assert_eq!((v.after, v.basis[0].range), (None, None));
        let p = s.begin_rewrite(spot, "", None, at(400)).unwrap();
        let r = p.req.rewrite.unwrap();
        assert_eq!((r.after, r.basis.len()), (None, 1));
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

        // 빈 줄 없이 줄만 바꿔 쓴 긴 글: 줄이 문단이다
        let lines: Vec<String> = (0..30)
            .map(|i| format!("{i}번째 줄이다. 골목과 나무와 더위를 생각나는 대로 적어 둔다."))
            .collect();
        let doc = lines.join("\n");
        let at_12 = lines[..12].join("\n").encode_utf16().count() + 4;
        assert_eq!(here(&doc, at_12).unwrap(), lines[12]);
    }

    #[test]
    fn records_from_before_there_was_text_still_open_and_can_be_written() {
        let mut s = open(BODY, PURPOSE);
        let old = r#"{"suggest":1,"brain":"mock","model":"echo","chars":10,"cards":0,"dropped":[],
            "items":[{"what":"그늘과 기온","why":"비어 있다","basis":[{"kind":"here","title":"","text":"그해 여름 골목은 유난히 더웠다."}]}]}"#;
        s.store.append_event(5, kind::SUGGESTED, old).unwrap();
        let item = s.suggest_view().unwrap().items.remove(0);
        let v = last(&item);
        assert_eq!((v.text.as_str(), v.make, v.after), ("", None, None));
        assert!(v.basis[0].range.is_some());
        let p = s
            .begin_rewrite((item.event, 0, 0), "", None, at(10))
            .unwrap();
        let v = s.finish_suggest(&p, &answer(&p), Some(DAY), 20).unwrap();
        let v = last(&v.items[0]);
        assert!(v.make.is_some() && !v.text.is_empty());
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
        assert!(s.store.usage_on(DAY).unwrap().is_empty());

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
        receive(&mut s, None, 15);
        let p = s.begin_suggest(None, at(30), false).unwrap();
        s.finish_suggest(&p, &Err(BrainError::Refused), None, 40)
            .unwrap_err();
        assert_eq!(s.suggest_view().unwrap().done.unwrap().at, 20);

        let mut s = open("짧다.", "");
        assert!(s.suggest_view().unwrap().short.is_some());
        assert!(s.begin_suggest(None, at(1), false).is_err());
        assert!(s.take_suggest(at(1), None).unwrap().is_none());
    }
}
