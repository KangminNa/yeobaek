//! 작성 출처(내부용). 본문을 처음부터 끝까지 빈틈없는 구간으로 나눠 누가 썼는지 든다.
//!
//! 사용자에게 비율이나 표시로 보여주려는 것이 아니다. 신호(망설임, 새 키워드, 초점)가
//! 사람이 쓴 구간에서만 나오게 하려는 것이다. AI 문단에는 망설임이 없고, AI 문단이 카드 낱말을 쓰면
//! 채택으로 잡혀 지표가 부풀려진다.
//!
//! 위치는 편집기와 같은 UTF-16 단위다. 편집이 올 때마다 구간을 옮긴다.
//! 되돌리기·다시하기·옮기기로 다시 들어온 글은 방금 지운 구간에서 출처를 찾아 되살린다. 못 찾으면 `Unknown`.

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

use crate::text::similarity;

/// AI 구간을 사람이 고쳐 써서 원래 글과의 유사도가 이 값 밑으로 내려가면 사람 구간이 된다(차단 함수와 같은 기준)
pub const REWRITTEN_BELOW: f32 = 0.6;
/// 많이 고쳐 썼어도 이만큼 손대지 않고 이어진 조각은 AI가 쓴 문장이다
const SENTENCE_CHARS: usize = 25;
/// 되살리기에 쓰려고 기억하는 지운 구간 수
const GRAVEYARD: usize = 400;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    /// 직접 타이핑
    Human,
    /// 써줘로 넣음
    AiWrite,
    /// 선택한 글을 써줘로 바꿈
    AiEdit,
    /// 밖에서 붙여넣음, 끌어넣음
    Paste,
    /// 기록이 시작되기 전부터 있던 글, 앱 밖에서 고친 글. 누가 썼는지 모른다
    Unknown,
}

impl Origin {
    /// 신호를 셀 때 사람 글로 치는가. 기록 전 글은 사용자의 글로 본다(그 글로 처음 패널을 채운다)
    pub fn counts_as_human(self) -> bool {
        matches!(self, Origin::Human | Origin::Unknown)
    }

    fn is_ai(self) -> bool {
        matches!(self, Origin::AiWrite | Origin::AiEdit)
    }
}

/// 넣는 글의 출처
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Insert {
    /// 이 출처로(`make`는 써줘 요청 번호)
    As(Origin, Option<i64>),
    /// 되돌리기, 다시하기, 옮기기: 방금 지운 같은 글이 있으면 그 출처를 되살린다
    Restore,
    /// 붙여넣기: 방금 잘라 낸 같은 글이면 옮긴 것이다. 아니면 밖에서 온 글
    Paste,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Segment {
    /// UTF-16 길이
    pub len: usize,
    pub origin: Origin,
    /// 써줘 요청 번호(make 이벤트). AI 구간과, 그것을 고쳐 써서 사람 글이 된 구간에
    pub make: Option<i64>,
}

/// 저장하는 모양: [start, end) UTF-16
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub origin: Origin,
    pub make: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutOfRange {
    pub pos: usize,
    pub len: usize,
}

#[derive(Debug, Clone, Default)]
pub struct Provenance {
    segs: Vec<Segment>,
    /// 최근에 지운 (글, 구간). 되살리기용
    graveyard: VecDeque<(String, Vec<Segment>)>,
}

fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

const NEWLINE: u16 = b'\n' as u16;

/// 잘라 낸 글(`gone`) 속의 `text` 구간. 앞뒤 줄바꿈은 붙일 때 달라질 수 있다
fn moved(gone: &str, segs: &[Segment], text: &str) -> Option<Vec<Segment>> {
    if text.trim().is_empty() || gone.trim_matches('\n') != text {
        return None;
    }
    let mut p = Provenance {
        segs: segs.to_vec(),
        ..Default::default()
    };
    let from = utf16_len(gone) - utf16_len(gone.trim_start_matches('\n'));
    Some(p.cut(from, utf16_len(text)))
}

fn is_blank(unit: u16) -> bool {
    char::from_u32(unit.into()).is_some_and(char::is_whitespace)
}

/// [a, b)에서 글자가 있는 줄 전부의 자리. 빈칸과 줄바꿈뿐이면 없다(앞 문단의 줄을 끌어오지 않는다)
fn lines_around(units: &[u16], a: usize, b: usize) -> Option<(usize, usize)> {
    let part = units.get(a..b)?;
    let first = a + part.iter().position(|u| !is_blank(*u))?;
    let last = a + part.iter().rposition(|u| !is_blank(*u))?;
    let from = units[..first].iter().rposition(|u| *u == NEWLINE);
    let to = units[last..].iter().position(|u| *u == NEWLINE);
    Some((
        from.map_or(0, |i| i + 1),
        to.map_or(units.len(), |i| last + i),
    ))
}

impl Provenance {
    /// 누가 썼는지 모르는 본문 하나로 시작한다
    pub fn unknown(doc: &str) -> Self {
        let mut p = Self::default();
        p.push(Segment {
            len: utf16_len(doc),
            origin: Origin::Unknown,
            make: None,
        });
        p
    }

    /// 저장해 둔 구간으로. 본문 길이와 맞지 않거나 빈틈·겹침이 있으면 `None`
    pub fn from_spans(spans: &[Span], doc: &str) -> Option<Self> {
        let mut p = Self::default();
        let mut at = 0;
        for s in spans {
            if s.start != at || s.end < s.start {
                return None;
            }
            p.push(Segment {
                len: s.end - s.start,
                origin: s.origin,
                make: s.make,
            });
            at = s.end;
        }
        (at == utf16_len(doc)).then_some(p)
    }

    pub fn len(&self) -> usize {
        self.segs.iter().map(|s| s.len).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn spans(&self) -> Vec<Span> {
        let mut at = 0;
        self.segs
            .iter()
            .map(|s| {
                let span = Span {
                    start: at,
                    end: at + s.len,
                    origin: s.origin,
                    make: s.make,
                };
                at += s.len;
                span
            })
            .collect()
    }

    /// [pos, pos+len)가 모두 사람 글인가. 길이 0이면 참
    pub fn is_human(&self, pos: usize, len: usize) -> bool {
        self.overlapping(pos, len)
            .all(|s| s.origin.counts_as_human())
    }

    fn overlapping(&self, pos: usize, len: usize) -> impl Iterator<Item = &Segment> {
        let end = pos + len;
        let mut at = 0;
        self.segs.iter().filter(move |s| {
            let (a, b) = (at, at + s.len);
            at = b;
            a < end && pos < b
        })
    }

    /// 편집 하나. `deleted`를 지우고 `inserted`를 넣는다
    pub fn apply(
        &mut self,
        pos: usize,
        deleted: &str,
        inserted: &str,
        how: Insert,
    ) -> Result<(), OutOfRange> {
        let del = utf16_len(deleted);
        if pos + del > self.len() {
            return Err(OutOfRange { pos, len: del });
        }
        let removed = self.cut(pos, del);
        // 이번에 지운 것을 묻기 전에 찾는다: 새로 친 글을 지우며 앞서 지운 글을 되살리는 ⌘Z가 있다
        let back = matches!(how, Insert::Restore).then(|| self.restore(inserted));
        if !deleted.is_empty() {
            self.graveyard.push_back((deleted.to_string(), removed));
            if self.graveyard.len() > GRAVEYARD {
                self.graveyard.pop_front();
            }
        }
        if inserted.is_empty() {
            return Ok(());
        }
        let segs = match how {
            Insert::As(origin, make) => vec![Segment {
                len: utf16_len(inserted),
                origin,
                make,
            }],
            Insert::Restore => back.unwrap_or_default(),
            Insert::Paste => {
                let text = inserted.trim_matches('\n');
                let cut = self
                    .graveyard
                    .iter()
                    .rev()
                    .find_map(|(t, s)| moved(t, s, text));
                let paste = |len| Segment {
                    len,
                    origin: Origin::Paste,
                    make: None,
                };
                match cut {
                    Some(segs) => {
                        let head =
                            utf16_len(inserted) - utf16_len(inserted.trim_start_matches('\n'));
                        let tail = utf16_len(inserted) - utf16_len(inserted.trim_end_matches('\n'));
                        [vec![paste(head)], segs, vec![paste(tail)]].concat()
                    }
                    None => vec![paste(utf16_len(inserted))],
                }
            }
        };
        self.insert(pos, segs);
        Ok(())
    }

    fn restore(&mut self, text: &str) -> Vec<Segment> {
        if let Some(i) = self.graveyard.iter().rposition(|(t, _)| t == text) {
            return self.graveyard.remove(i).map(|(_, s)| s).unwrap_or_default();
        }
        // 한 글자씩 지운 것을 한 번에 되돌렸다: 방금 지운 조각들을 잇는다(Backspace는 나중에 지운 것이 앞이다)
        for back in [true, false] {
            let mut all = String::new();
            for k in (0..self.graveyard.len()).rev() {
                let t = &self.graveyard[k].0;
                if back {
                    all.push_str(t);
                } else {
                    all.insert_str(0, t);
                }
                if all.len() >= text.len() {
                    if all != text {
                        break;
                    }
                    let mut parts: Vec<_> = self.graveyard.drain(k..).map(|(_, s)| s).collect();
                    if back {
                        parts.reverse();
                    }
                    return parts.into_iter().flatten().collect();
                }
            }
        }
        vec![Segment {
            len: utf16_len(text),
            origin: Origin::Unknown,
            make: None,
        }]
    }

    /// 본문 전체를 다시 맞출 때(어긋남). 앞뒤로 같은 부분은 두고, 가운데 바뀐 곳을 `Unknown`으로
    pub fn resync(&mut self, old: &str, new: &str) {
        let (a, b): (Vec<u16>, Vec<u16>) =
            (old.encode_utf16().collect(), new.encode_utf16().collect());
        if a.len() != self.len() {
            *self = Self::unknown(new);
            return;
        }
        let pre = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
        let max_suf = a.len().min(b.len()) - pre;
        let suf = a
            .iter()
            .rev()
            .zip(b.iter().rev())
            .take(max_suf)
            .take_while(|(x, y)| x == y)
            .count();
        self.cut(pre, a.len() - pre - suf);
        self.insert(
            pre,
            vec![Segment {
                len: b.len() - pre - suf,
                origin: Origin::Unknown,
                make: None,
            }],
        );
    }

    /// 신호용 본문: 사람 글이 아닌 곳의 글자를 공백으로 가린다. 줄바꿈은 두어 문단 모양을 지킨다
    pub fn mask(&self, doc: &str) -> String {
        let mut out = String::with_capacity(doc.len());
        let mut chars = doc.chars();
        for s in &self.segs {
            let mut units = 0;
            while units < s.len {
                let Some(c) = chars.next() else { return out };
                units += c.len_utf16();
                out.push(if s.origin.counts_as_human() || c == '\n' {
                    c
                } else {
                    ' '
                });
            }
        }
        out.extend(chars);
        out
    }

    /// 요청 번호가 달린 글이 있는 줄(0부터)과 그 글자 수. 빈칸뿐인 곳은 뺀다
    pub fn makes_by_line(&self, doc: &str) -> Vec<(usize, i64, usize)> {
        let mut out: Vec<(usize, i64, usize)> = Vec::new();
        let mut units = doc.encode_utf16();
        let mut line = 0;
        for s in &self.segs {
            for u in units.by_ref().take(s.len) {
                if u == NEWLINE {
                    line += 1;
                }
                let Some(make) = s.make.filter(|_| !is_blank(u)) else {
                    continue;
                };
                match out.last_mut() {
                    Some(l) if (l.0, l.1) == (line, make) => l.2 += 1,
                    _ => out.push((line, make, 1)),
                }
            }
        }
        out
    }

    /// 요청마다 AI 구간의 자리 [처음, 끝). 사이에 낀 다른 글도 든다
    fn ai_extents(&self) -> Vec<(i64, usize, usize)> {
        let mut out: Vec<(i64, usize, usize)> = Vec::new();
        for s in self.spans().into_iter().filter(|s| s.origin.is_ai()) {
            let Some(id) = s.make else { continue };
            match out.iter_mut().find(|(m, _, _)| *m == id) {
                Some(e) => e.2 = s.end,
                None => out.push((id, s.start, s.end)),
            }
        }
        out
    }

    /// AI 구간을 고쳐 쓴 만큼 사람 구간으로 바꾼다. `original`은 요청 번호로 처음 넣은 글을 준다.
    /// 그 요청이 차지한 자리(사이에 사람이 친 글 포함)가 원래 글과 많이 달라졌으면 사람 글이다. 그래도 손대지 않은 문장
    /// ([`SENTENCE_CHARS`] 넘게 이어진 조각)은 AI로 둔다: 뒤를 지우기만 한 글, 빈칸을 길게 채운 글.
    /// 통째로 사람 글이 된 요청 번호를 돌려준다. 고쳐 쓴 글에도 번호는 남는다([`Self::makes_by_line`])
    pub fn settle(&mut self, doc: &str, original: impl Fn(i64) -> Option<String>) -> Vec<i64> {
        let units: Vec<u16> = doc.encode_utf16().collect();
        let mut changed = Vec::new();
        for (id, a, b) in self.ai_extents() {
            let Some(orig) = original(id) else { continue };
            let now = String::from_utf16_lossy(units.get(a..b).unwrap_or_default());
            if similarity(&now, &orig) >= REWRITTEN_BELOW {
                continue;
            }
            let mut left = false;
            for s in &mut self.segs {
                if s.make != Some(id) || !s.origin.is_ai() {
                    continue;
                }
                if s.len >= SENTENCE_CHARS {
                    left = true;
                } else {
                    s.origin = Origin::Human;
                }
            }
            if left {
                continue;
            }
            changed.push(id);
            // 남은 조각까지 마저 고쳐도 그 글인 줄 알게, 고쳐 쓴 줄에 번호를 단다
            if let Some((from, to)) = lines_around(&units, a, b) {
                self.split_at(from);
                self.split_at(to);
                let (i, j) = (self.index_at(from), self.index_at(to));
                for s in &mut self.segs[i..j] {
                    if s.origin == Origin::Human {
                        s.make = s.make.or(Some(id));
                    }
                }
            }
        }
        self.merge();
        changed
    }

    /// [pos, pos+len)를 잘라내 돌려준다
    fn cut(&mut self, pos: usize, len: usize) -> Vec<Segment> {
        if len == 0 {
            return vec![];
        }
        self.split_at(pos);
        self.split_at(pos + len);
        let (i, j) = (self.index_at(pos), self.index_at(pos + len));
        let out = self.segs.drain(i..j).collect();
        self.merge();
        out
    }

    fn insert(&mut self, pos: usize, segs: Vec<Segment>) {
        self.split_at(pos);
        let i = self.index_at(pos);
        self.segs
            .splice(i..i, segs.into_iter().filter(|s| s.len > 0));
        self.merge();
    }

    /// `pos`가 구간 경계가 되게 나눈다
    fn split_at(&mut self, pos: usize) {
        let mut at = 0;
        for i in 0..self.segs.len() {
            let s = self.segs[i];
            if pos > at && pos < at + s.len {
                self.segs[i].len = pos - at;
                self.segs.insert(
                    i + 1,
                    Segment {
                        len: at + s.len - pos,
                        ..s
                    },
                );
                return;
            }
            at += s.len;
        }
    }

    /// `pos`에서 시작하는 구간의 번호(경계여야 한다). 끝이면 구간 수
    fn index_at(&self, pos: usize) -> usize {
        let mut at = 0;
        for (i, s) in self.segs.iter().enumerate() {
            if at >= pos {
                return i;
            }
            at += s.len;
        }
        self.segs.len()
    }

    fn push(&mut self, s: Segment) {
        if s.len > 0 {
            self.segs.push(s);
            self.merge();
        }
    }

    /// 이웃한 같은 출처를 합친다
    fn merge(&mut self) {
        let mut out: Vec<Segment> = Vec::with_capacity(self.segs.len());
        for s in self.segs.drain(..) {
            if s.len == 0 {
                continue;
            }
            match out.last_mut() {
                Some(l) if l.origin == s.origin && l.make == s.make => l.len += s.len,
                _ => out.push(s),
            }
        }
        self.segs = out;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn origins(p: &Provenance) -> Vec<(usize, usize, Origin)> {
        p.spans()
            .into_iter()
            .map(|s| (s.start, s.end, s.origin))
            .collect()
    }

    const HUMAN: Insert = Insert::As(Origin::Human, None);

    #[test]
    fn spans_cover_the_whole_doc_after_edits() {
        let mut p = Provenance::unknown("가나다");
        p.apply(3, "", "라마", HUMAN).unwrap();
        p.apply(1, "", "AI 글", Insert::As(Origin::AiWrite, Some(7)))
            .unwrap();
        p.apply(0, "", "붙임", Insert::As(Origin::Paste, None))
            .unwrap();
        assert_eq!(
            origins(&p),
            [
                (0, 2, Origin::Paste),
                (2, 3, Origin::Unknown),
                (3, 7, Origin::AiWrite),
                (7, 9, Origin::Unknown),
                (9, 11, Origin::Human),
            ]
        );
        // AI 구간 가운데를 지우면 그 구간만 줄어든다
        p.apply(4, "I ", "", HUMAN).unwrap();
        assert_eq!(
            p.spans()[2],
            Span {
                start: 3,
                end: 5,
                origin: Origin::AiWrite,
                make: Some(7)
            }
        );
        assert_eq!(p.len(), 9);
        assert!(p.is_human(0, 0));
        assert!(!p.is_human(3, 1));
        assert!(p.is_human(5, 4));
        assert_eq!(
            p.apply(9, "x", "", HUMAN),
            Err(OutOfRange { pos: 9, len: 1 })
        );
    }

    #[test]
    fn undo_restores_the_origin_of_deleted_text() {
        let doc = "사람 글. ";
        let mut p = Provenance::unknown("");
        p.apply(0, "", doc, HUMAN).unwrap();
        p.apply(6, "", "AI 문단.", Insert::As(Origin::AiWrite, Some(3)))
            .unwrap();
        // 지웠다가 되돌린다
        p.apply(6, "AI 문단.", "", HUMAN).unwrap();
        p.apply(6, "", "AI 문단.", Insert::Restore).unwrap();
        assert_eq!(p.spans()[1].origin, Origin::AiWrite);
        assert_eq!(p.spans()[1].make, Some(3));
        // 처음 보는 글을 되살리면 모른다
        p.apply(0, "", "새 글", Insert::Restore).unwrap();
        assert_eq!(p.spans()[0].origin, Origin::Unknown);
    }

    #[test]
    fn moving_a_paragraph_keeps_its_origin() {
        let ai = Insert::As(Origin::AiWrite, Some(3));
        let mut p = Provenance::unknown("내 글.");
        p.apply(4, "", "\n\nAI 글.", ai).unwrap();
        // 줄바꿈까지 잘라 줄바꿈 없이 붙여도 옮긴 것이다
        p.apply(4, "\n\nAI 글.", "", HUMAN).unwrap();
        p.apply(0, "", "AI 글.\n\n", Insert::Paste).unwrap();
        assert_eq!(origins(&p)[0], (0, 5, Origin::AiWrite));
        assert_eq!(p.makes_by_line("AI 글.\n\n내 글.")[0].1, 3);
        // 자른 적 없는 글은 밖에서 온 글이다
        p.apply(0, "", "딴 글", Insert::Paste).unwrap();
        assert_eq!(origins(&p)[0], (0, 3, Origin::Paste));
    }

    #[test]
    fn one_undo_restores_text_deleted_letter_by_letter() {
        for typed in ["", "새 말"] {
            let mut p = Provenance::default();
            p.apply(0, "", "나무다", Insert::As(Origin::AiWrite, Some(3)))
                .unwrap();
            for (at, c) in [(2, "다"), (1, "무"), (0, "나")] {
                p.apply(at, c, "", HUMAN).unwrap();
            }
            if !typed.is_empty() {
                p.apply(0, "", typed, HUMAN).unwrap();
            }
            p.apply(0, typed, "나무다", Insert::Restore).unwrap();
            assert_eq!(origins(&p), [(0, 3, Origin::AiWrite)], "{typed}");
        }
    }

    #[test]
    fn surrogate_pairs_count_as_two_units() {
        let mut p = Provenance::unknown("");
        p.apply(0, "", "😀a", HUMAN).unwrap();
        assert_eq!(p.len(), 3);
        p.apply(2, "", "AI", Insert::As(Origin::AiWrite, Some(1)))
            .unwrap();
        assert_eq!(p.mask("😀AIa"), "😀  a");
    }

    #[test]
    fn mask_hides_non_human_text_but_keeps_paragraphs() {
        let doc = "내 문단이다.\n\nAI가 쓴 문단.\n\n붙인 글";
        let mut p = Provenance::unknown("");
        p.apply(0, "", "내 문단이다.\n\n", HUMAN).unwrap();
        p.apply(
            9,
            "",
            "AI가 쓴 문단.\n\n",
            Insert::As(Origin::AiWrite, Some(1)),
        )
        .unwrap();
        p.apply(19, "", "붙인 글", Insert::As(Origin::Paste, None))
            .unwrap();
        let m = p.mask(doc);
        assert_eq!(m.chars().count(), doc.chars().count());
        assert!(m.starts_with("내 문단이다.\n\n"));
        assert!(!m.contains("AI") && !m.contains("붙인"));
        assert_eq!(crate::text::paragraphs(&m), ["내 문단이다."]);
    }

    #[test]
    fn rewritten_ai_text_becomes_human() {
        let orig = "긴 문맥에서 모델은 가운데 정보를 잘 쓰지 못한다.";
        let mut doc = orig.to_string();
        let mut p = Provenance::unknown("");
        p.apply(0, "", orig, Insert::As(Origin::AiWrite, Some(5)))
            .unwrap();
        let original = |id| (id == 5).then(|| orig.to_string());

        // 조금 고치면(앞에 붙여 쓰기) 그대로 AI 구간
        p.apply(0, "", "아주 ", HUMAN).unwrap();
        doc.insert_str(0, "아주 ");
        assert!(p.settle(&doc, original).is_empty());
        assert_eq!(
            origins(&p),
            [(0, 3, Origin::Human), (3, utf16_len(&doc), Origin::AiWrite)]
        );

        // 거의 다 바꾸면 사람 구간("아주 긴 " 뒤를 통째로 고쳐 씀)
        let units: Vec<u16> = doc.encode_utf16().collect();
        let deleted = String::from_utf16(&units[5..]).unwrap();
        let rewritten = "위치 인코딩 때문에 앞부분이 흐려진다고 본다.";
        p.apply(5, &deleted, rewritten, HUMAN).unwrap();
        doc = format!("{}{rewritten}", String::from_utf16(&units[..5]).unwrap());
        let (before, after) = ("앞 문단이다.\n\n", "\n\n뒤 문단이다.");
        p.apply(0, "", before, HUMAN).unwrap();
        p.apply(p.len(), "", after, HUMAN).unwrap();
        let whole = format!("{before}{doc}{after}");
        assert_eq!(p.settle(&whole, original), [5]);
        assert!(p.spans().iter().all(|s| s.origin == Origin::Human));
        assert!(p.settle(&whole, original).is_empty(), "한 번만 알린다");
        // 고쳐 쓴 문단에는 번호가 남아, 남은 AI 글자까지 고쳐도 그 글인 줄 안다. 다 지우면 없다
        let from = utf16_len(before);
        p.apply(from, "아주 긴 ", "", HUMAN).unwrap();
        let rest: String = doc.chars().skip(5).collect();
        let whole = format!("{before}{rest}{after}");
        let written = rest.chars().filter(|c| !c.is_whitespace()).count();
        assert_eq!(p.makes_by_line(&whole), [(2, 5, written)]);
        p.apply(from, &rest, "", HUMAN).unwrap();
        assert!(p.makes_by_line(&format!("{before}{after}")).is_empty());
    }

    #[test]
    fn blank_lines_left_behind_are_not_the_writers_paragraph() {
        let mut p = Provenance::unknown("");
        p.apply(0, "", "앞 문단이다.", HUMAN).unwrap();
        let ai = "그늘이 있던 자리에는 볕이 그대로 떨어졌다.";
        let how = Insert::As(Origin::AiWrite, Some(5));
        p.apply(7, "", &format!("\n\n{ai}"), how).unwrap();
        // 넣은 글만 골라 지웠다. 앞의 빈 줄은 남았다
        p.apply(9, ai, "", HUMAN).unwrap();
        assert!(p.makes_by_line("앞 문단이다.\n\n").is_empty());
        assert_eq!(p.settle("앞 문단이다.\n\n", |_| Some(ai.into())), [5]);
        assert!(p.makes_by_line("앞 문단이다.\n\n").is_empty());
    }

    #[test]
    fn filling_a_blank_leaves_the_sentences_around_it_ai() {
        let blank = "[나무가 베이던 날 본 것]";
        let head = "그늘이 있던 자리에는 볕이 그대로 떨어졌고 골목은 한여름 내내 비어 있었다. ";
        let tail = " 베어 낸 자리를 덮은 것은 아스팔트였고, 골목은 그만큼 더 뜨거워졌다.";
        let whole = format!("{head}{blank}{tail}");
        let mine =
            "아침 일곱 시에 트럭 두 대가 와서 길을 막았다. 인부 셋이 톱을 꺼냈다. ".repeat(4);
        let mut p = Provenance::unknown("");
        p.apply(0, "", &whole, Insert::As(Origin::AiWrite, Some(5)))
            .unwrap();
        p.apply(utf16_len(head), blank, &mine, HUMAN).unwrap();
        let doc = format!("{head}{mine}{tail}");
        assert!(p.settle(&doc, |_| Some(whole.clone())).is_empty());
        let all: Vec<_> = p.spans().iter().map(|s| (s.origin, s.make)).collect();
        assert_eq!(
            all,
            [
                (Origin::AiWrite, Some(5)),
                (Origin::Human, None),
                (Origin::AiWrite, Some(5))
            ]
        );
    }

    #[test]
    fn resync_marks_only_the_changed_middle_unknown() {
        let mut p = Provenance::unknown("");
        p.apply(0, "", "앞 글 뒤 글", HUMAN).unwrap();
        p.resync("앞 글 뒤 글", "앞 글 바뀐 뒤 글");
        assert_eq!(
            origins(&p),
            [
                (0, 4, Origin::Human),
                (4, 7, Origin::Unknown),
                (7, 10, Origin::Human)
            ]
        );
        assert_eq!(p.len(), utf16_len("앞 글 바뀐 뒤 글"));
    }

    #[test]
    fn stored_spans_round_trip_and_reject_gaps() {
        let mut p = Provenance::unknown("가나");
        p.apply(2, "", "다", Insert::As(Origin::AiEdit, Some(2)))
            .unwrap();
        let spans = p.spans();
        assert_eq!(
            Provenance::from_spans(&spans, "가나다").unwrap().spans(),
            spans
        );
        assert!(Provenance::from_spans(&spans, "가나다라").is_none());
        let gap = vec![Span {
            start: 1,
            end: 3,
            origin: Origin::Human,
            make: None,
        }];
        assert!(Provenance::from_spans(&gap, "가나다").is_none());
    }

    #[test]
    fn cutting_ai_text_down_is_not_rewriting_it() {
        let one = "가로수 그늘 아래는 햇볕 드는 길보다 한낮에 평균 2.3도 낮았다고 한다.";
        let whole = format!(
            "그늘은 생각보다 큰 일을 하고 있었다. {one} 우리 골목이 잃은 것은 그 2.3도였는지도 모른다."
        );
        let original = |id| (id == 5).then(|| whole.clone());
        let placed = || {
            let mut p = Provenance::unknown("");
            p.apply(0, "", &whole, Insert::As(Origin::AiWrite, Some(5)))
                .unwrap();
            p
        };
        let (head, tail) = whole.split_once(one).unwrap();

        // 가운데 한 문장만 남기고 앞뒤를 지웠다: 그대로 AI 글
        let mut p = placed();
        p.apply(utf16_len(head) + utf16_len(one), tail, "", HUMAN)
            .unwrap();
        p.apply(0, head, "", HUMAN).unwrap();
        assert!(p.settle(one, original).is_empty());
        assert_eq!(p.spans()[0].origin, Origin::AiWrite);

        // 낱말 하나만 남기고 새로 썼다: 사람 글
        let mut p = placed();
        let mine = " 결과로 보면 가운데 정보 손실은 줄어든다.";
        p.apply(3, whole.strip_prefix("그늘은").unwrap(), mine, HUMAN)
            .unwrap();
        assert_eq!(p.settle(&format!("그늘은{mine}"), original), [5]);
    }
}
