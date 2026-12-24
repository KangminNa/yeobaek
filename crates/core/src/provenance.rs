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

use crate::text::{char_len, containment, similarity};

/// AI 구간을 사람이 고쳐 써서 원래 글과의 유사도가 이 값 밑으로 내려가면 사람 구간이 된다(차단 함수와 같은 기준)
pub const REWRITTEN_BELOW: f32 = 0.6;
/// 지우기만 한 것은 고쳐 쓴 것이 아니다. 한 문장쯤은 남아야 그렇게 본다(낱말 몇 개만 남기고 새로 썼으면 고쳐 쓴 것이다)
const SENTENCE_CHARS: usize = 25;

/// 지금 글이 처음 넣은 글을 얼마나 지니고 있나
fn kept(now: &str, original: &str) -> f32 {
    let same = similarity(now, original);
    if char_len(now) < SENTENCE_CHARS {
        return same;
    }
    same.max(containment(now, original))
}
/// 되살리기에 쓰려고 기억하는 지운 구간 수
const GRAVEYARD: usize = 32;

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
}

/// 넣는 글의 출처
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Insert {
    /// 이 출처로(`make`는 써줘 요청 번호)
    As(Origin, Option<i64>),
    /// 되돌리기, 다시하기, 옮기기: 방금 지운 같은 글이 있으면 그 출처를 되살린다
    Restore,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Segment {
    /// UTF-16 길이
    pub len: usize,
    pub origin: Origin,
    /// 써줘 요청 번호(make 이벤트). AI 구간에만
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
            Insert::Restore => self.restore(inserted),
        };
        self.insert(pos, segs);
        Ok(())
    }

    fn restore(&mut self, text: &str) -> Vec<Segment> {
        if let Some(i) = self.graveyard.iter().rposition(|(t, _)| t == text) {
            return self.graveyard.remove(i).map(|(_, s)| s).unwrap_or_default();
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

    /// AI 구간을 고쳐 쓴 만큼 사람 구간으로 바꾼다. `original`은 요청 번호로 처음 넣은 글을 준다.
    /// 처음 구간 시작부터 마지막 구간 끝까지(사이에 사람이 친 글 포함)를 원래 글과 비교한다. 바꾼 요청 번호를 돌려준다
    pub fn settle(&mut self, doc: &str, original: impl Fn(i64) -> Option<String>) -> Vec<i64> {
        let units: Vec<u16> = doc.encode_utf16().collect();
        let mut extents: Vec<(i64, usize, usize)> = Vec::new();
        for s in self.spans() {
            let Some(id) = s.make else { continue };
            match extents.iter_mut().find(|(m, _, _)| *m == id) {
                Some(e) => e.2 = s.end,
                None => extents.push((id, s.start, s.end)),
            }
        }
        let mut changed = Vec::new();
        for (id, a, b) in extents {
            let Some(orig) = original(id) else { continue };
            let now = String::from_utf16_lossy(units.get(a..b).unwrap_or_default());
            if kept(&now, &orig) < REWRITTEN_BELOW {
                for s in self.segs.iter_mut().filter(|s| s.make == Some(id)) {
                    s.origin = Origin::Human;
                    s.make = None;
                }
                changed.push(id);
            }
        }
        if !changed.is_empty() {
            self.merge();
        }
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
        assert_eq!(p.settle(&doc, original), [5]);
        assert!(
            p.spans()
                .iter()
                .all(|s| s.origin == Origin::Human && s.make.is_none())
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
