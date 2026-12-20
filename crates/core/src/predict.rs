//! 곧 필요할 자료: 예측한 다음 주제가 맞았는지 본다(모델 없음).
//!
//! 예측은 두뇌가 차면 보내기 때 함께 낸다("이 글이 곧 다룰 주제"와 그 주제를 쓸 때 나올 낱말).
//! 앱은 예측한 때의 문단들을 기준으로 두고, 그 뒤 사람이 새로 쓴 문단에 주제 낱말이 나오면 적중,
//! 새 문단이 [`MISS_AFTER_PARAGRAPHS`]개 지나도록 안 나오면 빗나감으로 센다(카드가 흐려지는 기준과 같다).
//! 다음 문장이 아니라 다음 주제를 맞히는 것이라 문단 단위로 본다.

use std::collections::HashSet;

use crate::keyword;
use crate::text::{paragraphs, sentence_hash};

/// 새 문단이 이만큼 지나도록 주제가 안 나오면 빗나감
pub const MISS_AFTER_PARAGRAPHS: usize = 6;
/// 주제 낱말이 이만큼(낱말이 그보다 적으면 모두) 나오면 적중
pub const HIT_WORDS: usize = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// 아직 모른다. 예측 뒤 다 쓴 새 문단 수
    Open {
        written: usize,
    },
    /// 이 문단에서 주제가 나왔다
    Hit {
        paragraph: String,
    },
    Missed,
}

/// 문단마다의 열쇠(해시). 예측한 때 이것을 기준으로 남긴다
pub fn paragraph_keys(human: &str) -> Vec<String> {
    paragraphs(human).iter().map(|p| sentence_hash(p)).collect()
}

/// 주제 낱말을 키워드 꼴로(조사 떼기, 겹침 없음). "위치 인코딩" 같은 구는 낱말로 나눈다
pub fn topic_words(terms: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in terms.iter().flat_map(|t| keyword::keywords(t)) {
        if !out.contains(&w) {
            out.push(w);
        }
    }
    out
}

/// 예측이 맞았는가. `human`은 사람이 쓴 글만 남긴 지금 본문, `baseline`은 예측한 때의 문단 열쇠.
/// 기준에 없던 문단(새로 쓰거나 고친 문단)만 본다. 쓰는 중인 마지막 문단도 적중으로는 보지만,
/// 빗나감을 셀 때는 다 쓴 문단만 센다
pub fn judge(baseline: &HashSet<String>, human: &str, terms: &[String]) -> Outcome {
    let words = topic_words(terms);
    if words.is_empty() {
        return Outcome::Missed;
    }
    let need = HIT_WORDS.min(words.len());
    let ps = paragraphs(human);
    let mut written = 0;
    for (i, p) in ps.iter().enumerate() {
        if baseline.contains(&sentence_hash(p)) {
            continue;
        }
        let here: HashSet<String> = keyword::keywords(p).into_iter().collect();
        if words.iter().filter(|w| here.contains(*w)).count() >= need {
            return Outcome::Hit {
                paragraph: p.clone(),
            };
        }
        if i + 1 < ps.len() {
            written += 1;
        }
    }
    if written >= MISS_AFTER_PARAGRAPHS {
        Outcome::Missed
    } else {
        Outcome::Open { written }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base(doc: &str) -> HashSet<String> {
        paragraph_keys(doc).into_iter().collect()
    }

    #[test]
    fn topic_words_split_phrases_and_drop_particles() {
        let t = vec!["위치 인코딩".to_string(), "인코딩은".into(), "RoPE".into()];
        assert_eq!(topic_words(&t), vec!["위치", "인코딩", "rope"]);
    }

    #[test]
    fn hit_when_a_new_paragraph_takes_up_the_topic() {
        let before = "서론이다. 긴 문맥 문제를 다룬다.";
        let b = base(before);
        let terms = vec!["위치 인코딩".to_string(), "회전".into()];
        // 예측한 때 있던 문단에 낱말이 있어도 세지 않는다
        let old = "위치 인코딩과 회전을 이미 말했다.";
        let b2 = base(old);
        assert_eq!(judge(&b2, old, &terms), Outcome::Open { written: 0 });

        let now = format!("{before}\n\n원인은 위치 인코딩에 있다고 본다.");
        assert_eq!(
            judge(&b, &now, &terms),
            Outcome::Hit {
                paragraph: "원인은 위치 인코딩에 있다고 본다.".into()
            }
        );
    }

    #[test]
    fn one_word_is_not_enough_when_there_are_more() {
        let terms = vec!["위치 인코딩".to_string()];
        let now = "위치만 바뀌었다.\n\n";
        assert_eq!(
            judge(&HashSet::new(), now, &terms),
            Outcome::Open { written: 0 }
        );
    }

    #[test]
    fn missed_after_six_finished_paragraphs_without_the_topic() {
        let terms = vec!["위치 인코딩".to_string()];
        let mut doc = String::new();
        for i in 0..6 {
            doc.push_str(&format!("다른 이야기 {i}번째 문단.\n\n"));
        }
        // 마지막 문단은 쓰는 중이라 세지 않는다
        assert_eq!(
            judge(&HashSet::new(), &doc, &terms),
            Outcome::Open { written: 5 }
        );
        doc.push_str("또 다른 이야기.");
        assert_eq!(judge(&HashSet::new(), &doc, &terms), Outcome::Missed);
        assert_eq!(judge(&HashSet::new(), "아무 글", &[]), Outcome::Missed);
    }
}
