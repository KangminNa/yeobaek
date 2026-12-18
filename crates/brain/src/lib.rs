//! 두뇌는 갈아끼우는 부품이다. 모든 두뇌는 `collect()`(차면 보내기)와 `ask()`(그냥 물어보기)만 구현한다.
//! 도구의 가치는 두뇌 밖(신호, 정책, 검증)에 있다.
//!
//! 두뇌의 출력은 이 크레이트의 [`collect`], [`ask`]를 거쳐서만 밖으로 나간다.
//! 두 함수는 차단 함수(`yeobaek_core::guard`)를 반드시 지나게 한다.

use std::fmt;

use serde::Serialize;
use yeobaek_core::guard::{self, GuardConfig, Item, Verdict};

pub mod mock;

/// 차면 보내기 묶음.
///
/// 타이밍 필드를 두지 않는다(원칙: 쓰는 행동 데이터는 사용자 컴퓨터 밖으로 나가지 않는다).
/// 망설임은 결론(먼저 볼 문장, 찾을 낱말)으로만 담긴다.
#[derive(Debug, Clone, Default, Serialize)]
pub struct CollectPacket {
    /// 목적 파일 원문. 요약하지 않는다
    pub purpose: String,
    /// 고정한 결정 원문
    pub pins: Vec<String>,
    /// 최근 문단
    pub recent: Vec<String>,
    /// 먼저 볼 문장
    pub focus: Vec<String>,
    /// 찾을 낱말
    pub search_terms: Vec<String>,
    /// 이번 호출은 초점 밖(반론, 다른 관점)을 찾는다
    pub explore: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct AskRequest {
    pub question: String,
    pub purpose: String,
    pub pins: Vec<String>,
    pub draft: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrainError {
    /// 401: 자동 수집을 멈추고 다시 연결을 안내한다
    Unauthorized,
    /// 429: 기다렸다 재시도, 반복되면 자동 수집을 잠시 멈춘다
    RateLimited,
    /// 하루 한도에 닿음: 자동 수집만 멈춘다
    OverBudget,
    Unavailable(String),
}

impl fmt::Display for BrainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BrainError::Unauthorized => write!(f, "인증이 끊겼습니다. 다시 연결해 주세요"),
            BrainError::RateLimited => write!(f, "요청이 너무 많습니다. 잠시 뒤 다시 시도합니다"),
            BrainError::OverBudget => write!(f, "오늘 자동 수집 한도에 닿았습니다"),
            BrainError::Unavailable(why) => write!(f, "두뇌를 쓸 수 없습니다: {why}"),
        }
    }
}

impl std::error::Error for BrainError {}

pub trait Brain {
    fn name(&self) -> &str;
    /// 차면 보내기. 날것의 항목을 돌려준다. 밖에서는 [`collect`]로 부른다
    fn collect(&mut self, packet: &CollectPacket) -> Result<Vec<Item>, BrainError>;
    /// 그냥 물어보기. 날것의 항목을 돌려준다. 밖에서는 [`ask`]로 부른다
    fn ask(&mut self, req: &AskRequest) -> Result<Vec<Item>, BrainError>;
}

/// 차면 보내기 + 차단 함수. `draft`는 초안 전체(비교용, 두뇌로 가지 않음)
pub fn collect(
    brain: &mut dyn Brain,
    packet: &CollectPacket,
    draft: &str,
    cfg: &GuardConfig,
) -> Result<Verdict, BrainError> {
    let items = brain.collect(packet)?;
    Ok(guard::filter(draft, items, cfg))
}

/// 그냥 물어보기 + 차단 함수
pub fn ask(
    brain: &mut dyn Brain,
    req: &AskRequest,
    cfg: &GuardConfig,
) -> Result<Verdict, BrainError> {
    let items = brain.ask(req)?;
    Ok(guard::filter(&req.draft, items, cfg))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::MockBrain;

    const DRAFT: &str = "대규모 언어 모델은 긴 문맥에서 앞부분의 정보를 잘 활용하지 못하는 경향이 있다.\n\n\
                         이 글은 그 원인을 위치 인코딩에서 찾는다.";

    /// 개발 순서 2단계 기준: 시험용 두뇌의 되풀이 항목이 전부 막힌다
    #[test]
    fn mock_echo_is_always_blocked_on_ask() {
        let mut b = MockBrain::default();
        let req = AskRequest {
            question: "이 문단 어때?".into(),
            draft: DRAFT.into(),
            ..Default::default()
        };
        let v = ask(&mut b, &req, &GuardConfig::default()).unwrap();
        assert_eq!(v.blocked.len(), 1);
        assert_eq!(v.kept.len(), 2);
    }

    #[test]
    fn mock_echo_is_always_blocked_on_collect() {
        let mut b = MockBrain::default();
        let packet = CollectPacket {
            recent: vec![DRAFT.into()],
            ..Default::default()
        };
        let v = collect(&mut b, &packet, DRAFT, &GuardConfig::default()).unwrap();
        assert_eq!(v.blocked.len(), 1);
        assert_eq!(v.kept.len(), 2);
    }
}
