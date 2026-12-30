//! 반박할 주장 고르기. 모델 없이 이 컴퓨터에서 계산한다(비용 0).
//!
//! 기획서: "망설임 × 중심성 순으로 주장을 틀렸다고 가정하고 검토한다."
//!
//! - 주장: 사람이 쓴 문장 가운데 15자 이상이고, 제목(`#`)이나 물음이 아닌 것.
//!   AI가 쓴 글, 붙여넣은 글이 섞인 문장은 사용자의 주장이 아니므로 고르지 않는다.
//! - 망설임: 그 문장 자리에서 썼다 지운 표현([`Mark`])의 수와 길이.
//!   멈춘 시간, 쓰는 속도는 아직 쓰지 않는다(글 위치를 따라가지 못한다).
//! - 중심성: 목적의 "하고 싶은 말"(연구 질문, 기여 포함)와 낱말이 겹치는 정도, 뒤 문장이 그 문장의 낱말을 이어 쓰는 정도.
//! - 점수: (0.2 + 중심성) × (1 + 망설임). 망설임이 없어도 중심적인 문장은 검토하고,
//!   중심성이 아직 0인 문장(글 끝에서 막 쓴 문장은 뒤에 기대는 문장이 없다)도 망설였으면 검토한다.
//!
//! 숫자는 모두 출발점이다. 써 보며 고친다.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::keyword;
use crate::purpose::Purpose;
use crate::text::{char_len, sentence_hash, similarity};

/// 이보다 짧은 문장은 주장으로 보지 않는다
pub const MIN_CLAIM_CHARS: usize = 15;
/// 고민한 곳이 이 문장의 것인지 볼 때 쓰는 유사도(글자 바이그램)
pub const MARK_SIMILARITY: f32 = 0.5;
/// 목적과 비교할 칸
const PURPOSE_FIELDS: &[&str] = &["하고 싶은 말", "연구 질문", "기여"];
/// 중심성이 0이어도 망설임이 점수가 되게 더하는 값
pub const CENTRALITY_FLOOR: f32 = 0.2;
/// 목적 낱말을 이만큼 담으면 목적 쪽 중심성이 꽉 찬다
const PURPOSE_WORDS_FULL: usize = 4;

/// 망설인 흔적: 썼다 지운 표현과, 그때 그 자리에 있던 문장. 이 컴퓨터 밖으로 나가지 않는다
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mark {
    pub sentence: String,
    pub deleted: String,
}

/// 반박 후보
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Claim {
    pub sentence: String,
    /// [`sentence_hash`]. 같은 문장인지 볼 때 쓴다
    pub hash: String,
    /// 본문에서의 자리(편집기 위치, UTF-16 [from, to))
    pub range: [usize; 2],
    pub hesitation: f32,
    pub centrality: f32,
    pub score: f32,
}

/// 본문의 문장 자리(바이트 [from, to)). 줄바꿈과 문장 끝(마침표류 + 공백)에서 자르고 앞뒤 공백을 뺀다
pub fn sentence_spans(doc: &str) -> Vec<(usize, usize)> {
    let is_end = |c: char| matches!(c, '.' | '?' | '!' | '。' | '？' | '！');
    let mut out = Vec::new();
    let mut start = 0;
    let mut it = doc.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        let cut = if c == '\n' {
            Some((i, i + 1))
        } else if is_end(c) && it.peek().is_none_or(|(_, n)| n.is_whitespace()) {
            Some((i + c.len_utf8(), i + c.len_utf8()))
        } else {
            None
        };
        if let Some((end, next)) = cut {
            push_trimmed(doc, start, end, &mut out);
            start = next;
        }
    }
    push_trimmed(doc, start, doc.len(), &mut out);
    out
}

fn push_trimmed(doc: &str, from: usize, to: usize, out: &mut Vec<(usize, usize)>) {
    let s = &doc[from..to];
    let lead = s.len() - s.trim_start().len();
    let t = s.trim();
    if !t.is_empty() {
        out.push((from + lead, from + lead + t.len()));
    }
}

/// 반박 후보를 점수 순으로. `human`은 사람이 쓴 글만 남긴 본문(`provenance::Provenance::mask`,
/// 글자 수가 `doc`과 같다)이다. 사람이 쓰지 않은 글자가 하나라도 섞인 문장은 뺀다
pub fn claims(doc: &str, human: &str, purpose: &Purpose, marks: &[Mark]) -> Vec<Claim> {
    let human: Vec<char> = human.chars().collect();
    let spans = sentence_spans(doc);
    // 바이트 → 글자, UTF-16 자리
    let mut char_at = Vec::with_capacity(spans.len());
    {
        let (mut chars, mut units, mut byte) = (0usize, 0usize, 0usize);
        let mut iter = doc.char_indices().peekable();
        for &(from, to) in &spans {
            let mut pos = [(0, 0); 2];
            for (k, target) in [from, to].into_iter().enumerate() {
                while byte < target {
                    let Some((_, c)) = iter.next() else { break };
                    chars += 1;
                    units += c.len_utf16();
                    byte += c.len_utf8();
                }
                pos[k] = (chars, units);
            }
            char_at.push(pos);
        }
    }

    let words: Vec<HashSet<String>> = spans
        .iter()
        .map(|&(a, b)| keyword::keywords(&doc[a..b]).into_iter().collect())
        .collect();
    let goal: HashSet<String> = PURPOSE_FIELDS
        .iter()
        .filter_map(|f| purpose.get(f))
        .flat_map(keyword::keywords)
        .collect();

    let mut out = Vec::new();
    for (i, &(a, b)) in spans.iter().enumerate() {
        let s = &doc[a..b];
        if !is_claim(s) {
            continue;
        }
        let [(c0, u0), (c1, u1)] = char_at[i];
        let by_human = human
            .get(c0..c1)
            .is_some_and(|h| h.iter().copied().eq(s.chars()));
        if !by_human {
            continue;
        }
        let centrality = centrality(&words, i, &goal);
        let hesitation = hesitation(s, marks);
        out.push(Claim {
            sentence: s.to_string(),
            hash: sentence_hash(s),
            range: [u0, u1],
            hesitation,
            centrality,
            score: (CENTRALITY_FLOOR + centrality) * (1.0 + hesitation),
        });
    }
    // 점수가 같으면 앞 문장이 먼저(sort_by는 안정 정렬)
    out.sort_by(|x, y| y.score.total_cmp(&x.score));
    out
}

fn is_claim(s: &str) -> bool {
    char_len(s) >= MIN_CLAIM_CHARS && !s.starts_with('#') && !s.ends_with('?') && !s.ends_with('？')
}

/// 목적 낱말을 담은 정도와 뒤 문장이 기대는 정도의 평균. 목적이 비었으면 뒤 문장만 본다
fn centrality(words: &[HashSet<String>], i: usize, goal: &HashSet<String>) -> f32 {
    let mine = &words[i];
    let later = &words[i + 1..];
    let lean = if later.is_empty() || mine.is_empty() {
        0.0
    } else {
        later.iter().filter(|w| !w.is_disjoint(mine)).count() as f32 / later.len() as f32
    };
    if goal.is_empty() {
        return lean;
    }
    let full = goal.len().min(PURPOSE_WORDS_FULL) as f32;
    let aim = (mine.intersection(goal).count() as f32 / full).min(1.0);
    (aim + lean) / 2.0
}

/// 이 문장 자리에서 썼다 지운 흔적. 흔적 하나에 1, 지운 글 30자마다 1을 더한다
fn hesitation(s: &str, marks: &[Mark]) -> f32 {
    marks
        .iter()
        .filter(|m| {
            let at = m.sentence.trim();
            char_len(at) >= 4 && (s.contains(at) || similarity(s, at) >= MARK_SIMILARITY)
        })
        .fold(0.0, |sum, m| {
            sum + 1.0 + char_len(m.deleted.trim()) as f32 / 30.0
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn purpose(one: &str) -> Purpose {
        Purpose::parse(&format!("## 하고 싶은 말\n{one}\n"))
    }

    #[test]
    fn spans_cut_at_sentence_ends_and_lines() {
        let doc = "  첫 문장이다. 3.14는 숫자다!\n\n# 제목\n끝";
        let got: Vec<&str> = sentence_spans(doc)
            .into_iter()
            .map(|(a, b)| &doc[a..b])
            .collect();
        assert_eq!(got, vec!["첫 문장이다.", "3.14는 숫자다!", "# 제목", "끝"]);
    }

    #[test]
    fn picks_human_statements_with_utf16_ranges() {
        let doc = "😀 긴 문맥에서 모델은 가운데 정보를 잘 쓰지 못한다. 왜 그런지 아직 모르는 걸까?\n# 이것은 제목이라서 빠지는 줄이다\n짧은 문장.";
        let got = claims(doc, doc, &Purpose::parse(""), &[]);
        assert_eq!(got.len(), 1);
        let c = &got[0];
        assert_eq!(
            c.sentence,
            "😀 긴 문맥에서 모델은 가운데 정보를 잘 쓰지 못한다."
        );
        let units: Vec<u16> = doc.encode_utf16().collect();
        assert_eq!(
            String::from_utf16(&units[c.range[0]..c.range[1]]).unwrap(),
            c.sentence
        );
    }

    #[test]
    fn sentences_with_ai_or_pasted_text_are_not_claims() {
        let doc =
            "사람이 직접 쓴 주장은 이렇게 길게 이어진다. AI가 써 준 문장도 충분히 길게 이어진다.";
        let cut = doc.find("AI").unwrap();
        let human: String = doc[..cut].to_string() + &" ".repeat(doc[cut..].chars().count());
        let got = claims(doc, &human, &Purpose::parse(""), &[]);
        assert_eq!(got.len(), 1);
        assert!(got[0].sentence.starts_with("사람이"));
    }

    #[test]
    fn central_and_hesitant_sentences_come_first() {
        let doc = "중간 문장은 여기에 놓여 있는 그냥 설명이다. \
                   긴 문맥에서 모델은 가운데 정보를 놓친다. \
                   그래서 가운데 정보는 다시 앞으로 옮겨야 한다. \
                   모델 평가는 가운데 정보까지 따로 봐야 한다.";
        let p = purpose("긴 문맥 모델이 가운데 정보를 놓친다");
        let plain = claims(doc, doc, &p, &[]);
        assert!(plain[0].sentence.starts_with("긴 문맥에서"), "{plain:?}");
        assert_eq!(
            plain.last().unwrap().centrality,
            0.0,
            "목적과 안 겹치고 뒤에서 기대지 않음"
        );

        // 셋째 문장에서 오래 망설였다
        let marks = vec![
            Mark {
                sentence: "그래서 가운데 정보는".into(),
                deleted: "아마도 반드시 언제나 틀림없이".into(),
            },
            Mark {
                sentence: "그래서 가운데 정보는 다시".into(),
                deleted: "확실히 그렇다고 볼 수 있".into(),
            },
        ];
        let hes = claims(doc, doc, &p, &marks);
        assert!(hes[0].sentence.starts_with("그래서"), "{hes:?}");
        assert!(hes[0].hesitation > 2.0);
    }
}
