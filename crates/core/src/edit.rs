//! 편집기에서 온 편집을 신호로 바꾼다.
//!
//! 편집기는 조합이 끝난 글자만 보낸다(한글 조합 중 입력과 자모 지우기는 편집기 쪽에서 거른다).
//! 여기서는 받은 편집으로 본문 사본을 따라가며 "썼다 지운 표현", "오래 멈춤", "문단 완성"을 찾는다.
//! 붙여넣기, 끌어넣기, 되돌리기, 써줘 넣기는 사람이 쓴 것이 아니므로 신호를 만들지 않는다.
//! 사람이 쓰지 않은 글(작성 출처가 사람이 아닌 구간)을 지우는 것도 망설임이 아니다([`Tracker::apply_as`]).
//!
//! 위치(`pos`)는 편집기 좌표, 즉 UTF-16 코드 단위다. 웹 편집기가 그렇게 세기 때문이다.

use serde::{Deserialize, Serialize};

use crate::signal::{Signal, Weights};
use crate::text::{char_len, sentence_around};

/// 망설인 곳을 몇 개까지 들고 있나
pub const MAX_HESITATIONS: usize = 5;

/// 편집이 어떻게 들어왔나
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Via {
    /// 타이핑(조합이 끝난 글자)
    Type,
    /// 지우기
    Delete,
    Paste,
    Drop,
    Undo,
    Redo,
    Other,
    /// 찾아 바꾸기. 사람이 고른 말이지만 낱말을 한꺼번에 갈아 끼운 것이라, 지운 말을 망설임으로 세지 않는다
    Replace,
    /// 써줘 미리보기를 넣음
    AiWrite,
    /// 선택한 글을 써줘 미리보기로 바꿈
    AiEdit,
    /// 카드의 출처를 달았다: `[2]`와 목록의 `[2] 제목, 주소`
    Cite,
    /// 블록 표시 줄(`[[블록 3]]`)을 넣음. 글이 아니라 블록의 자리다
    Block,
}

impl Via {
    /// 사람이 이 자리에서 쓴 것인가. 신호는 사람이 쓴 것에서만 나온다
    pub fn is_human(self) -> bool {
        matches!(self, Via::Type | Via::Delete)
    }
}

/// 편집 하나. `deleted`는 지운 원문이다. 이 글은 사용자 컴퓨터 밖으로 나가지 않는다
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Edit {
    pub at_ms: u64,
    /// 편집 시작 위치(UTF-16)
    pub pos: usize,
    pub deleted: String,
    pub inserted: String,
    pub via: Via,
    /// 써줘 요청 번호(make 이벤트). `AiWrite`, `AiEdit`에만
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub make: Option<i64>,
}

/// 편집을 적용할 수 없다. 편집기와 사본이 어긋났다는 뜻이다
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutOfSync {
    pub pos: usize,
}

/// 이어서 지우는 중인 구간
#[derive(Debug, Clone, Default)]
struct DeleteRun {
    /// 지운 글, 본문 순서대로
    text: String,
    /// 지금 구간의 시작 위치(UTF-16)
    pos: usize,
}

impl DeleteRun {
    /// 이어서 지우는 것인가: 바로 앞(Backspace)이나 바로 뒤(Delete)
    fn continues(&self, e: &Edit) -> bool {
        !e.deleted.is_empty() && (e.pos == self.pos || e.pos + utf16_len(&e.deleted) == self.pos)
    }
}

/// 본문 사본과 지우기 구간을 들고 신호를 만든다
#[derive(Debug, Clone)]
pub struct Tracker {
    doc: String,
    weights: Weights,
    last_at: Option<u64>,
    run: Option<DeleteRun>,
    hesitations: Vec<Hesitation>,
}

/// 망설인 곳: 썼다 지운 표현과, 지금 그 자리에 있는 문장. 이 컴퓨터 밖으로 나가지 않는다
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Hesitation {
    pub at_ms: u64,
    pub deleted: String,
    /// 지운 자리를 담은 지금 문장. 비어 있을 수 있다(지운 뒤 아직 안 씀). 멈출 때마다 본문에서 다시 읽는다
    pub sentence: String,
    /// 지운 자리(UTF-16). 편집마다 따라 옮긴다
    #[serde(skip)]
    pub pos: usize,
}

impl Tracker {
    pub fn new(doc: impl Into<String>, weights: Weights) -> Self {
        Self {
            doc: doc.into(),
            weights,
            last_at: None,
            run: None,
            hesitations: Vec::new(),
        }
    }

    /// 최근 망설인 곳, 오래된 것부터
    pub fn hesitations(&self) -> &[Hesitation] {
        &self.hesitations
    }

    pub fn doc(&self) -> &str {
        &self.doc
    }

    /// 저장할 때 편집기의 본문과 맞춘다. 어긋났으면 `true`
    pub fn resync(&mut self, doc: &str) -> bool {
        let drifted = self.doc != doc;
        if drifted {
            self.doc = doc.to_string();
            self.run = None;
            // 자리를 잃었다. 그 문장이 남아 있으면 거기로, 없으면 잊는다
            self.hesitations
                .retain_mut(|h| match self.doc.find(&h.sentence) {
                    Some(at) if !h.sentence.is_empty() => {
                        h.pos = utf16_len(&self.doc[..at]);
                        true
                    }
                    _ => false,
                });
        }
        drifted
    }

    /// 편집 하나를 적용하고, 생긴 신호를 돌려준다
    pub fn apply(&mut self, e: &Edit) -> Result<Vec<Signal>, OutOfSync> {
        self.apply_as(e, e.via.is_human())
    }

    /// `human`이 거짓이면 본문만 따라가고 신호를 내지 않는다(작성 출처가 사람이 아닌 글을 지울 때)
    pub fn apply_as(&mut self, e: &Edit, human: bool) -> Result<Vec<Signal>, OutOfSync> {
        let mut out = Vec::new();

        if let Some(last) = self.last_at {
            let gap = e.at_ms.saturating_sub(last);
            if gap >= self.weights.long_pause_ms {
                out.extend(self.close_run());
                out.push(Signal::LongPause { ms: gap });
            }
        }
        self.last_at = Some(e.at_ms);

        let start = byte_at(&self.doc, e.pos).ok_or(OutOfSync { pos: e.pos })?;
        let end = start + e.deleted.len();
        if self.doc.get(start..end) != Some(e.deleted.as_str()) {
            return Err(OutOfSync { pos: e.pos });
        }
        self.doc.replace_range(start..end, &e.inserted);
        for h in &mut self.hesitations {
            h.pos = moved(h.pos, e);
        }
        if let Some(run) = &mut self.run
            && !(human && run.continues(e))
        {
            run.pos = moved(run.pos, e); // 다른 곳을 고쳤다. 곧 닫히지만 자리는 맞아야 한다
        }

        if !human {
            out.extend(self.close_run());
            return Ok(out);
        }

        if !e.deleted.is_empty() {
            self.extend_run(e, &mut out);
        }
        if !e.inserted.is_empty() {
            // 지운 자리에 바로 쳐도(선택 후 타이핑) 지우기는 끝난 것이다
            out.extend(self.close_run());
            if e.inserted.contains('\n') && ends_paragraph(&self.doc[..start + e.inserted.len()]) {
                out.push(Signal::ParagraphDone);
            }
        }
        Ok(out)
    }

    /// 입력이 멈췄다. 이어서 지우던 구간을 닫는다
    pub fn idle(&mut self) -> Vec<Signal> {
        let out = self.close_run().into_iter().collect();
        // 토막이나 이미 지운 문장이 남지 않게
        for h in &mut self.hesitations {
            h.sentence = sentence_at(&self.doc, h.pos);
        }
        out
    }

    fn extend_run(&mut self, e: &Edit, out: &mut Vec<Signal>) {
        let len = utf16_len(&e.deleted);
        match &mut self.run {
            // 뒤로 지우기(Backspace): 지운 글이 구간 앞에 붙는다
            Some(run) if e.pos + len == run.pos => {
                run.text.insert_str(0, &e.deleted);
                run.pos = e.pos;
            }
            // 앞으로 지우기(Delete): 같은 자리에서 뒤 글자가 지워진다
            Some(run) if e.pos == run.pos => run.text.push_str(&e.deleted),
            _ => {
                out.extend(self.close_run());
                self.run = Some(DeleteRun {
                    text: e.deleted.clone(),
                    pos: e.pos,
                });
            }
        }
    }

    /// 구간을 닫는다. 짧은 지우기(오타 고치기)는 신호가 아니다
    fn close_run(&mut self) -> Option<Signal> {
        let run = self.run.take()?;
        let text = run.text.trim().to_string();
        if char_len(&text) < self.weights.deleted_min_chars {
            return None;
        }
        let sentence = sentence_at(&self.doc, run.pos);
        self.hesitations.push(Hesitation {
            at_ms: self.last_at.unwrap_or(0),
            deleted: text.clone(),
            sentence,
            pos: run.pos,
        });
        if self.hesitations.len() > MAX_HESITATIONS {
            self.hesitations.remove(0);
        }
        Some(Signal::Deleted { text })
    }
}

/// 커서 앞 글이 "내용 있는 줄 + 빈 줄 + 지금 줄(비어 있음)"로 끝나면 문단이 막 끝났다.
/// 빈 줄을 더 쳐도 다시 세지 않는다
fn ends_paragraph(before: &str) -> bool {
    let lines: Vec<&str> = before.rsplitn(4, '\n').collect();
    // rsplitn은 뒤에서부터: [지금 줄, 빈 줄, 앞 문단의 마지막 줄, ...]
    lines.len() >= 3
        && lines[0].trim().is_empty()
        && lines[1].trim().is_empty()
        && !lines[2].trim().is_empty()
}

/// 편집 뒤에 그 자리가 간 곳. 지워진 가운데였으면 지운 곳의 시작
fn moved(pos: usize, e: &Edit) -> usize {
    let end = e.pos + utf16_len(&e.deleted);
    if pos <= e.pos {
        pos
    } else if pos >= end {
        pos - end + e.pos + utf16_len(&e.inserted)
    } else {
        e.pos
    }
}

/// 그 자리(UTF-16)를 담은 지금 문장
pub fn sentence_at(doc: &str, pos16: usize) -> String {
    byte_at(doc, pos16)
        .map(|b| sentence_around(doc, b))
        .unwrap_or_default()
}

/// UTF-16 위치를 바이트 위치로. 글자 가운데를 가리키면 `None`
fn byte_at(s: &str, pos16: usize) -> Option<usize> {
    let mut seen = 0;
    for (i, c) in s.char_indices() {
        if seen == pos16 {
            return Some(i);
        }
        seen += c.len_utf16();
        if seen > pos16 {
            return None;
        }
    }
    (seen == pos16).then_some(s.len())
}

fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tracker(doc: &str) -> Tracker {
        Tracker::new(doc, Weights::default())
    }

    fn typed(at: u64, pos: usize, s: &str) -> Edit {
        Edit {
            at_ms: at,
            pos,
            deleted: String::new(),
            inserted: s.into(),
            via: Via::Type,
            make: None,
        }
    }

    fn deleted(at: u64, pos: usize, s: &str) -> Edit {
        Edit {
            at_ms: at,
            pos,
            deleted: s.into(),
            inserted: String::new(),
            via: Via::Delete,
            make: None,
        }
    }

    /// 한 글자씩 뒤로 지운다
    fn backspace_all(t: &mut Tracker, at: u64, end: usize, s: &str) -> Vec<Signal> {
        let mut out = Vec::new();
        let chars: Vec<char> = s.chars().collect();
        let mut pos = end;
        for (i, c) in chars.iter().rev().enumerate() {
            pos -= c.len_utf16();
            out.extend(
                t.apply(&deleted(at + i as u64, pos, &c.to_string()))
                    .unwrap(),
            );
        }
        out
    }

    #[test]
    fn applies_edits_with_utf16_positions() {
        let mut t = tracker("가나다");
        t.apply(&typed(0, 1, "x")).unwrap();
        assert_eq!(t.doc(), "가x나다");
        // 이모지는 UTF-16으로 2칸
        let mut t = tracker("😀가");
        t.apply(&typed(0, 2, "y")).unwrap();
        assert_eq!(t.doc(), "😀y가");
        assert!(t.apply(&typed(0, 1, "z")).is_err(), "이모지 가운데");
    }

    /// 긴 말을 여러 곳에서 바꿔도 망설인 곳이 생기지 않는다(같은 편집을 쳐서 하면 생긴다)
    #[test]
    fn find_and_replace_is_not_hesitation() {
        let run = |via| {
            let mut t = tracker("재생에너지 발전소. 재생에너지 발전소.");
            let mut out = Vec::new();
            for pos in [11, 0] {
                let e = Edit {
                    at_ms: 0,
                    pos,
                    deleted: "재생에너지 발전소".into(),
                    inserted: "풍력".into(),
                    via,
                    make: None,
                };
                out.extend(t.apply(&e).unwrap());
            }
            out.extend(t.idle());
            (out.len(), t.hesitations().len(), t.doc().to_string())
        };
        assert_eq!(run(Via::Replace), (0, 0, "풍력. 풍력.".into()));
        assert_eq!(run(Via::Type).1, 2);
    }

    #[test]
    fn wrong_deleted_text_is_out_of_sync() {
        let mut t = tracker("가나다");
        assert_eq!(t.apply(&deleted(0, 0, "나")), Err(OutOfSync { pos: 0 }));
    }

    #[test]
    fn backspacing_a_phrase_is_one_deleted_signal() {
        let phrase = "아마도 그럴 것이다";
        let mut t = tracker(phrase);
        let mut sig = backspace_all(&mut t, 0, phrase.encode_utf16().count(), phrase);
        sig.extend(t.idle());
        assert_eq!(
            sig,
            vec![Signal::Deleted {
                text: phrase.into()
            }]
        );
        assert_eq!(t.doc(), "");
    }

    #[test]
    fn hesitation_remembers_the_sentence_where_it_happened() {
        let doc = "앞 문장. 이것은 아마도 거의 확실히 틀린 주장이다.";
        let mut t = tracker(doc);
        let gone = "아마도 거의 확실히 틀린 ";
        let start = doc.find(gone).unwrap();
        let end16 = doc[..start + gone.len()].encode_utf16().count();
        backspace_all(&mut t, 0, end16, gone);
        t.idle();
        let h = &t.hesitations()[0];
        assert_eq!(h.deleted, "아마도 거의 확실히 틀린");
        assert_eq!(h.sentence, "이것은 주장이다.");
    }

    #[test]
    fn fixing_a_typo_is_not_a_signal() {
        let mut t = tracker("오타타");
        let sig = t.apply(&deleted(0, 2, "타")).unwrap();
        assert!(sig.is_empty());
        assert!(t.idle().is_empty());
    }

    #[test]
    fn forward_delete_joins_the_run() {
        let mut t = tracker("지울 문장을 앞에서부터");
        let mut sig = Vec::new();
        for c in "지울 문장을 앞에서".chars() {
            sig.extend(t.apply(&deleted(0, 0, &c.to_string())).unwrap());
        }
        sig.extend(t.idle());
        assert_eq!(
            sig,
            vec![Signal::Deleted {
                text: "지울 문장을 앞에서".into()
            }]
        );
    }

    #[test]
    fn typing_closes_the_run() {
        let phrase = "확실하지 않은 주장";
        let mut t = tracker(phrase);
        let n = phrase.encode_utf16().count();
        let mut sig = backspace_all(&mut t, 0, n, phrase);
        sig.extend(t.apply(&typed(10, 0, "다른")).unwrap());
        assert_eq!(sig.len(), 1);
        assert!(t.idle().is_empty());
    }

    #[test]
    fn pasted_or_undone_text_makes_no_signal() {
        let mut t = tracker("");
        let mut e = typed(0, 0, "첫 문단입니다.\n\n");
        e.via = Via::Paste;
        assert!(t.apply(&e).unwrap().is_empty());
        let mut u = deleted(1, 0, "첫 문단입니다.\n\n");
        u.via = Via::Undo;
        assert!(t.apply(&u).unwrap().is_empty());
        assert_eq!(t.doc(), "");
    }

    #[test]
    fn second_enter_after_text_finishes_paragraph_once() {
        let mut t = tracker("주장 하나.");
        let n = t.doc().encode_utf16().count();
        assert!(t.apply(&typed(0, n, "\n")).unwrap().is_empty());
        assert_eq!(
            t.apply(&typed(1, n + 1, "\n")).unwrap(),
            vec![Signal::ParagraphDone]
        );
        assert!(t.apply(&typed(2, n + 2, "\n")).unwrap().is_empty());
    }

    #[test]
    fn long_pause_is_a_signal() {
        let mut t = tracker("");
        t.apply(&typed(0, 0, "가")).unwrap();
        let sig = t.apply(&typed(31_000, 1, "나")).unwrap();
        assert_eq!(sig, vec![Signal::LongPause { ms: 31_000 }]);
        assert!(t.apply(&typed(32_000, 2, "다")).unwrap().is_empty());
    }

    /// 화면(ui/src/input.ts)이 보내는 모양 그대로 읽힌다
    #[test]
    fn reads_edits_as_the_ui_sends_them() {
        let json = r#"[{"at_ms":1734500000000,"pos":7,"deleted":"","inserted":"할","via":"type"},
                       {"at_ms":1734500000001,"pos":9,"deleted":"k","inserted":"","via":"delete"},
                       {"at_ms":1734500000002,"pos":0,"deleted":"","inserted":"붙여넣은 글","via":"paste"}]"#;
        let edits: Vec<Edit> = serde_json::from_str(json).unwrap();
        assert_eq!(edits[0].inserted, "할");
        assert_eq!(edits[1].via, Via::Delete);
        assert_eq!(edits[2].via, Via::Paste);
    }

    #[test]
    fn resync_reports_drift() {
        let mut t = tracker("가");
        assert!(!t.resync("가"));
        assert!(t.resync("가나"));
        assert_eq!(t.doc(), "가나");
    }

    /// 문장 전체를 지우고 새로 쓴다. 굳은 토막("데")이 아니라 지금 문장이 남는다
    #[test]
    fn hesitations_follow_the_text_until_the_next_pause() {
        let mut t = tracker("사람이 줄었다. ");
        let old = "아마 일정 탓일 것이다.";
        t.apply(&typed(0, 9, old)).unwrap();
        backspace_all(&mut t, 10, 9 + utf16_len(old), old);
        for (i, c) in "데이터의 자리 때문이다.".chars().enumerate() {
            t.apply(&typed(30 + i as u64, 9 + i, &c.to_string()))
                .unwrap();
        }
        t.idle();
        assert_eq!(t.hesitations()[0].sentence, "데이터의 자리 때문이다.");
        // 앞에 글이 들어와도 따라간다(이모지는 2칸)
        t.apply(&typed(60, 0, "😀 첫 줄.\n\n")).unwrap();
        t.idle();
        assert_eq!(t.hesitations()[0].sentence, "데이터의 자리 때문이다.");
        // 그 문장까지 지우면 지운 문장은 남지 않는다
        let at = t.hesitations()[0].pos;
        t.apply(&deleted(70, at, "데이터의 자리 때문이다."))
            .unwrap();
        t.idle();
        assert!(
            t.hesitations()
                .iter()
                .all(|h| !h.sentence.contains("데이터"))
        );
        // 되돌리면 다시 그 문장이다
        t.apply(&Edit {
            via: Via::Undo,
            ..typed(80, at, "데이터의 자리 때문이다.")
        })
        .unwrap();
        t.idle();
        assert_eq!(t.hesitations()[0].sentence, "데이터의 자리 때문이다.");
    }

    #[test]
    fn deleting_then_editing_above_keeps_the_place() {
        let phrase = "아마도 그럴 것이다";
        let mut t = tracker(&format!("첫 줄.\n둘째 문장은 여기 {phrase}"));
        let end = utf16_len(t.doc());
        backspace_all(&mut t, 0, end, phrase);
        t.apply(&typed(20, 0, "더 긴 앞 문장이 들어왔다. "))
            .unwrap();
        assert_eq!(t.hesitations()[0].sentence, "둘째 문장은 여기");
        t.idle();
        assert_eq!(t.hesitations()[0].sentence, "둘째 문장은 여기");
    }

    #[test]
    fn resync_forgets_places_it_cannot_find() {
        let mut t = tracker("남는 문장 아마도 그럴 것이다. 끝.");
        t.apply(&deleted(0, 5, " 아마도 그럴 것이다")).unwrap();
        t.idle();
        t.resync("앞에 더한 줄.\n남는 문장. 끝.");
        assert_eq!(t.hesitations()[0].pos, 9);
        t.resync("모두 다른 글");
        assert!(t.hesitations().is_empty());
    }
}
