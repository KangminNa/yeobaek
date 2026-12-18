//! 글을 나누고 비교한다.
//!
//! 기획서의 "N자"는 모두 [`char_len`] 값이다. `str::len()`은 UTF-8 바이트 수라서
//! 한글 한 글자가 3이 된다.

use std::collections::HashSet;

/// 글자 수(유니코드 스칼라 값 개수).
pub fn char_len(s: &str) -> usize {
    s.chars().count()
}

/// 빈 줄로 문단을 나눈다. 문단 안의 줄바꿈은 그대로 둔다.
pub fn paragraphs(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur: Vec<&str> = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            if !cur.is_empty() {
                out.push(cur.join("\n"));
                cur.clear();
            }
        } else {
            cur.push(line.trim_end());
        }
    }
    if !cur.is_empty() {
        out.push(cur.join("\n"));
    }
    out
}

/// 문장으로 나눈다. 마침표류 뒤에 공백이나 끝이 올 때만 자른다(`3.14`는 자르지 않음).
/// 문단 안의 줄바꿈은 공백으로 본다.
pub fn sentences(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for para in paragraphs(text) {
        let mut cur = String::new();
        let mut it = para.chars().peekable();
        while let Some(c) = it.next() {
            cur.push(if c == '\n' { ' ' } else { c });
            let ends = matches!(c, '.' | '?' | '!' | '。' | '？' | '！');
            if ends && it.peek().is_none_or(|n| n.is_whitespace()) {
                flush(&mut cur, &mut out);
            }
        }
        flush(&mut cur, &mut out);
    }
    out
}

fn flush(cur: &mut String, out: &mut Vec<String>) {
    let s = cur.trim();
    if !s.is_empty() {
        out.push(s.to_string());
    }
    cur.clear();
}

/// 글자 바이그램 집합. 공백과 문장부호는 빼고 소문자로 맞춘다.
/// 형태소 분석 없이 한국어 조사 변화("모델은", "모델이")에 덜 흔들린다.
fn bigrams(s: &str) -> HashSet<(char, char)> {
    let cs: Vec<char> = s
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect();
    cs.windows(2).map(|w| (w[0], w[1])).collect()
}

/// 두 글의 유사도(글자 바이그램 Dice 계수, 0.0~1.0).
/// 차단 기준 0.6, 채택 기준 0.22는 이 척도 위의 숫자다.
pub fn similarity(a: &str, b: &str) -> f32 {
    let (x, y) = (bigrams(a), bigrams(b));
    if x.is_empty() || y.is_empty() {
        return 0.0;
    }
    let inter = x.intersection(&y).count();
    2.0 * inter as f32 / (x.len() + y.len()) as f32
}

/// 문장 해시(blake3). 공백 차이는 같은 문장으로 본다.
pub fn sentence_hash(s: &str) -> String {
    let norm = s.split_whitespace().collect::<Vec<_>>().join(" ");
    blake3::hash(norm.as_bytes()).to_hex().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn char_len_counts_characters_not_bytes() {
        assert_eq!(char_len("여백"), 2);
        assert_eq!("여백".len(), 6);
    }

    #[test]
    fn paragraphs_split_on_blank_lines() {
        let t = "첫 문단 첫 줄\n첫 문단 둘째 줄\n\n\n둘째 문단\r\n\r\n셋째 문단";
        assert_eq!(
            paragraphs(t),
            vec!["첫 문단 첫 줄\n첫 문단 둘째 줄", "둘째 문단", "셋째 문단"]
        );
    }

    #[test]
    fn sentences_split_korean_and_keep_decimals() {
        let t = "원주율은 3.14다. 정말 그런가?\n그렇다!\n\n새 문단";
        assert_eq!(
            sentences(t),
            vec!["원주율은 3.14다.", "정말 그런가?", "그렇다!", "새 문단"]
        );
    }

    #[test]
    fn similarity_bounds() {
        assert_eq!(similarity("언어 모델", "언어 모델"), 1.0);
        assert_eq!(similarity("가나다", "라마바"), 0.0);
        assert_eq!(similarity("", "언어"), 0.0);
        assert!(similarity("언어 모델은 길다", "언어 모델이 길다") > 0.6);
    }

    #[test]
    fn hash_ignores_whitespace_differences() {
        assert_eq!(
            sentence_hash("여백은  쓰지 않는다"),
            sentence_hash(" 여백은 쓰지\n않는다 ")
        );
        assert_ne!(
            sentence_hash("여백은 쓰지 않는다"),
            sentence_hash("여백은 쓴다")
        );
    }
}
