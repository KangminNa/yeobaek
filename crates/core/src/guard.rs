//! 차단 함수. 두뇌의 출력은 옆 칸에 가기 전에 여기를 지난다. 추천 글은 본문을 되풀이하지 않는지만 본다.
//! 원칙 "글은 쓰는 사람의 것이다"를 프롬프트가 아니라 코드로 지키는 곳이다.

use serde::{Deserialize, Serialize};

use crate::text::{char_len, sentences, similarity};

/// 두뇌가 낼 수 있는 항목의 종류. 본문 문장은 이 목록에 없다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    /// 근거
    Evidence,
    /// 반론
    Counter,
    /// 구조
    Structure,
    /// 빈틈
    Gap,
    /// 정보
    Info,
    /// 확인 항목
    Check,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub kind: ItemKind,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GuardConfig {
    /// 이보다 긴 항목은 버린다
    pub max_item_chars: usize,
    /// 이 길이 이상인 문장만 초안과 비교한다
    pub min_sentence_chars: usize,
    /// 초안 문장과 이 값 이상 비슷하면 버린다
    pub max_similarity: f32,
}

impl Default for GuardConfig {
    fn default() -> Self {
        Self {
            max_item_chars: 420,
            min_sentence_chars: 25,
            max_similarity: 0.6,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum BlockReason {
    TooLong { chars: usize },
    EchoesDraft { similarity: f32, sentence: String },
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Verdict {
    pub kept: Vec<Item>,
    pub blocked: Vec<(Item, BlockReason)>,
}

pub fn filter(draft: &str, items: Vec<Item>, cfg: &GuardConfig) -> Verdict {
    let draft_sentences = sentences(draft);
    let mut v = Verdict::default();
    for item in items {
        match check(&item, &draft_sentences, cfg) {
            None => v.kept.push(item),
            Some(reason) => v.blocked.push((item, reason)),
        }
    }
    v
}

fn check(item: &Item, draft: &[String], cfg: &GuardConfig) -> Option<BlockReason> {
    let chars = char_len(&item.text);
    if chars > cfg.max_item_chars {
        return Some(BlockReason::TooLong { chars });
    }
    for s in sentences(&item.text) {
        if char_len(&s) < cfg.min_sentence_chars {
            continue;
        }
        for d in draft {
            let sim = similarity(&s, d);
            if sim >= cfg.max_similarity {
                return Some(BlockReason::EchoesDraft {
                    similarity: sim,
                    sentence: s,
                });
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const DRAFT: &str = "대규모 언어 모델은 긴 문맥에서 앞부분의 정보를 잘 활용하지 못하는 경향이 있다.\n\n\
                         이 글은 그 원인을 위치 인코딩에서 찾는다.";

    fn item(kind: ItemKind, text: &str) -> Item {
        Item {
            kind,
            text: text.into(),
        }
    }

    #[test]
    fn blocks_rewritten_draft_sentence() {
        let echo = item(
            ItemKind::Info,
            "대규모 언어 모델은 긴 문맥에서 앞부분의 정보를 잘 활용하지 못하는 경향이 있다고 볼 수 있습니다.",
        );
        let v = filter(DRAFT, vec![echo], &GuardConfig::default());
        assert!(v.kept.is_empty());
        assert!(matches!(v.blocked[0].1, BlockReason::EchoesDraft { .. }));
    }

    #[test]
    fn keeps_unrelated_counterpoint() {
        let counter = item(
            ItemKind::Counter,
            "위치에 따른 성능 차이는 학습 데이터의 문서 길이 분포로도 설명될 수 있습니다. 두 설명을 가를 실험이 필요합니다.",
        );
        let v = filter(DRAFT, vec![counter], &GuardConfig::default());
        assert_eq!(v.kept.len(), 1);
        assert!(v.blocked.is_empty());
    }

    #[test]
    fn blocks_items_over_420_chars() {
        let long = item(ItemKind::Gap, &"가".repeat(421));
        let v = filter(DRAFT, vec![long], &GuardConfig::default());
        assert_eq!(v.blocked[0].1, BlockReason::TooLong { chars: 421 });
    }

    #[test]
    fn short_sentences_are_not_compared() {
        let short = item(ItemKind::Check, "이 글은 그 원인을 위치 인코딩에서 찾는다.");
        let v = filter(DRAFT, vec![short], &GuardConfig::default());
        assert_eq!(v.kept.len(), 1);
    }
}
