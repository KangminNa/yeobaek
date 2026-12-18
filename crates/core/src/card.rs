//! 패널 목록에 쌓이는 카드

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CardKind {
    /// 근거
    Evidence,
    /// 반론
    Counter,
    /// 정의
    Definition,
    /// 관련
    Related,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CardStatus {
    New,
    /// 이어 쓴 문단에 쓰임(암묵 피드백)
    Adopted,
    /// 문단 여러 개가 지나도록 쓰이지 않음
    Faded,
    /// 명시 피드백: 좋음
    Good,
    /// 명시 피드백: 아님
    Bad,
}

/// 검증 장치를 통과한 출처만 담긴다
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub title: String,
    /// DOI, arXiv 번호, 서재 경로 등
    pub locator: String,
    /// 원문에 실제로 있는 구절
    pub quote: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Card {
    pub id: String,
    pub kind: CardKind,
    pub about: String,
    pub summary: String,
    pub sources: Vec<Source>,
    pub keywords: Vec<String>,
    /// 카드를 만든 계기 문단
    pub anchor_text: String,
    pub status: CardStatus,
    pub trigger_reason: String,
    pub created_at_ms: u64,
}
