//! 쓰는 동안 생기는 신호와 그 무게. 숫자는 모두 출발점이고, 채택률을 보고 고친다.

use serde::{Deserialize, Serialize};

use crate::text::char_len;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Signal {
    /// 아직 안 다룬 새 키워드: 새 주제로 넘어감
    NewKeyword { word: String },
    /// 썼다 지운 표현: 망설이는 지점. 자동 수집에는 보내지 않는다.
    /// 대화에는 "고민한 곳" 항목으로 보이는 만큼 들어가고, 사용자가 칸에서 뺄 수 있다.
    Deleted { text: String },
    /// 오래 멈춤: 생각하는 중
    LongPause { ms: u64 },
    /// 문단 완성: 주장 하나가 끝남
    ParagraphDone,
    /// 목적 파일 수정: 기준이 바뀜
    PurposeEdited,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Weights {
    pub new_keyword: f32,
    pub deleted: f32,
    pub deleted_min_chars: usize,
    pub long_pause: f32,
    /// 기획서에 "오래 멈춤"의 길이가 없다. 트리거의 멈춤 판단(4초)과는 다른 값이어야 한다.
    pub long_pause_ms: u64,
    pub paragraph_done: f32,
    pub purpose_edited: f32,
}

impl Default for Weights {
    fn default() -> Self {
        Self {
            new_keyword: 1.0,
            deleted: 1.5,
            deleted_min_chars: 8,
            long_pause: 1.0,
            long_pause_ms: 30_000,
            paragraph_done: 3.0,
            purpose_edited: 5.0,
        }
    }
}

impl Weights {
    pub fn weight(&self, s: &Signal) -> f32 {
        match s {
            Signal::NewKeyword { .. } => self.new_keyword,
            Signal::Deleted { text } if char_len(text) >= self.deleted_min_chars => self.deleted,
            Signal::Deleted { .. } => 0.0,
            Signal::LongPause { ms } if *ms >= self.long_pause_ms => self.long_pause,
            Signal::LongPause { .. } => 0.0,
            Signal::ParagraphDone => self.paragraph_done,
            Signal::PurposeEdited => self.purpose_edited,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_deletions_weigh_nothing() {
        let w = Weights::default();
        assert_eq!(
            w.weight(&Signal::Deleted {
                text: "일곱글자입니다".into()
            }),
            0.0
        );
        assert_eq!(
            w.weight(&Signal::Deleted {
                text: "여덟 글자입니다".into()
            }),
            1.5
        );
    }

    #[test]
    fn paragraph_and_purpose_weights() {
        let w = Weights::default();
        assert_eq!(w.weight(&Signal::ParagraphDone), 3.0);
        assert_eq!(w.weight(&Signal::PurposeEdited), 5.0);
        assert_eq!(w.weight(&Signal::LongPause { ms: 4_000 }), 0.0);
    }
}
