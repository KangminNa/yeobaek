//! 두뇌는 갈아끼우는 부품이다. 모든 두뇌는 `collect()`(차면 보내기)와 `ask()`(그냥 물어보기)만 구현한다.
//! 도구의 가치는 두뇌 밖(신호, 정책, 검증)에 있다.
//!
//! 두뇌의 출력은 이 크레이트의 [`collect`], [`ask`]를 거쳐서만 밖으로 나간다.
//! 두 함수는 차단 함수(`yeobaek_core::guard`)를 반드시 지나게 한다.
//! 앱과 터미널은 두 함수를 직접 부르지 않고 [`proxy::Proxy`]를 부른다. 사용량 기록이 거기서 일어난다.

use std::fmt;

use serde::{Deserialize, Serialize};
use yeobaek_core::card::CardKind;
use yeobaek_core::guard::{self, BlockReason, GuardConfig, Item, ItemKind, Verdict};

use own::Cited;

pub mod anthropic;
pub mod beside;
pub mod block;
pub mod by_web;
pub mod cli;
pub mod compat;
pub mod config;
pub mod custom;
pub mod engine;
#[cfg(test)]
mod fake_http;
pub mod fetch;
pub mod google;
pub mod keys;
pub mod links;
pub mod lookup;
pub mod manage;
pub mod mock;
pub mod openai;
mod own;
pub mod proxy;
pub mod reading;
pub mod reference;
pub mod scholar;
pub mod sources;
pub mod suggest;
pub mod tools;
pub mod verify;
pub mod wire;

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

/// 그냥 물어보기(대화).
///
/// 원칙 "보이는 것이 맥락이다": 두뇌로 가는 것은 목적, 고정한 결정, 그리고 화면에 보인 맥락 항목(`context`)뿐이다.
/// 초안 전체(`draft`)는 차단 함수의 비교용이고 두뇌로 가지 않는다.
#[derive(Debug, Clone, Default, Serialize)]
pub struct AskRequest {
    pub question: String,
    /// 목적 파일 원문. 요약하지 않는다
    pub purpose: String,
    /// 고정한 결정 원문
    pub pins: Vec<String>,
    /// 화면에 보인 맥락 항목, 보이는 순서대로
    pub context: Vec<ContextPart>,
    /// 차단 함수 비교용. 두뇌로 가지 않는다
    #[serde(skip)]
    pub draft: String,
}

/// 써줘: 본문에 들어갈 글을 쓴다.
///
/// 패널 답과 달리 차단 함수를 지나지 않는다(문장을 쓰라고 부른 것이다). 대신 미리보기로만 뜨고,
/// 사용자가 넣기를 눌러야 본문이 되며, 넣은 구간은 작성 출처에 AI로 남는다.
/// 맥락은 대화와 같은 규칙이다: 목적, 고정한 결정, 화면에 보인 맥락 항목뿐.
#[derive(Debug, Clone, Default, Serialize)]
pub struct MakeRequest {
    pub instruction: String,
    pub purpose: String,
    pub pins: Vec<String>,
    pub context: Vec<ContextPart>,
    /// 고칠 글(선택한 부분). 없으면 그 자리에 새로 쓴다
    pub target: Option<String>,
    /// 이어서 고칠 때: 앞 요청과 그 미리보기
    pub previous: Option<Previous>,
    /// 웹에서 찾아 쓴다. 출처 번호([1])를 달고, 출처는 확인을 지난 것만 남는다
    pub research: bool,
    /// 맥락의 cards에 든 자료. 이번에 찾지 않았어도 출처로 댈 수 있다. 두뇌에는 구절을 보내지 않으므로 여기 것으로 다시 확인한다
    #[serde(skip)]
    pub known: Vec<SourceDraft>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Previous {
    pub instruction: String,
    pub text: String,
}

/// 써줘의 답. 미리보기로만 쓴다.
/// 두뇌가 낸 날것은 `text`에 `[1]` 같은 출처 번호를 달고 `sources`(1번부터)를 댄다.
/// [`make`]를 지나면 확인을 통과한 출처만 남고 번호가 다시 매겨지며, 끝에 출처 목록이 붙는다
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Made {
    pub text: String,
    pub sources: Vec<SourceDraft>,
    /// 이번 호출에서 실제로 본 주소(웹 검색 결과)
    pub seen: Vec<String>,
    /// 확인하지 못해 뺀 출처
    pub failures: Vec<SourceFailure>,
    /// 학술 색인에서 찾은 논문(확인할 때 다시 묻지 않게)
    pub papers: Vec<scholar::Paper>,
    /// 백과·책·통계에서 찾은 기록
    pub entries: Vec<reference::Entry>,
    pub usage: Usage,
}

/// 맥락 항목 하나. `tag`는 두뇌에게 보내는 이름(`near`, `cards` 등), `body`는 보내는 글(바깥에서 온 글이면 태그 꼴만 바뀐다)
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ContextPart {
    pub tag: String,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrainError {
    /// 401: 자동 수집을 멈추고 다시 연결을 안내한다
    Unauthorized,
    /// 429: 기다렸다 재시도, 반복되면 자동 수집을 잠시 멈춘다
    RateLimited,
    /// 하루 한도에 닿음: 자동 수집만 멈춘다
    OverBudget,
    /// 답이 정해진 형식(항목 종류 + 짧은 내용)이 아니다. 형식 밖 글은 패널에 보이지 않고 통째로 버린다
    Malformed(String),
    /// 모델이 답하지 않기로 했다(stop_reason: refusal)
    Refused,
    /// 사람이 고치거나 시간이 지나야 풀린다(Claude Code 로그인, 사용량 한도). 자동 수집을 잠시 멈췄다가 다시 해 본다.
    /// 앱 밖에서 풀리므로(터미널에서 로그인) [`BrainError::Unauthorized`]처럼 계속 멈추면 앱이 풀린 줄 모른다
    Blocked(String),
    Unavailable(String),
}

impl fmt::Display for BrainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BrainError::Unauthorized => write!(f, "인증이 끊겼습니다. 다시 연결해 주세요"),
            BrainError::RateLimited => write!(f, "요청이 너무 많습니다. 잠시 뒤 다시 시도합니다"),
            BrainError::OverBudget => write!(f, "오늘 자동 수집 한도에 닿았습니다"),
            BrainError::Malformed(why) => write!(f, "답이 정해진 형식이 아니라 버렸습니다: {why}"),
            BrainError::Refused => write!(f, "모델이 이 요청에 답하지 않았습니다"),
            BrainError::Blocked(why) => write!(f, "{why}"),
            BrainError::Unavailable(why) => write!(f, "두뇌를 쓸 수 없습니다: {why}"),
        }
    }
}

impl std::error::Error for BrainError {}

/// 한 번의 호출에 든 양. 프록시가 회사·모델별로 모아 기록한다
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Usage {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub searches: u64,
    /// 두뇌가 다른 모델에게 시킨 일(웹 검색, 쪽 읽기)에 든 입력 + 출력. Claude Code만 알려 준다.
    /// 글에 든 양에는 넣고 하루 한도([`config::Budget`])에는 넣지 않는다
    pub helper: u64,
}

impl Usage {
    pub fn add(&mut self, other: &Usage) {
        self.input += other.input;
        self.output += other.output;
        self.cache_read += other.cache_read;
        self.searches += other.searches;
        self.helper += other.helper;
    }
}

/// 두뇌의 날것 답. 항목은 아직 차단 함수를 지나지 않았다
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Reply {
    pub items: Vec<Item>,
    pub usage: Usage,
}

/// 두뇌가 댄 출처. 아직 확인하지 않았다
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceDraft {
    pub title: String,
    pub url: String,
    /// 원문에서 그대로 옮긴 구절. 확인 장치가 원문에서 이 구절을 찾는다
    pub quote: String,
}

/// 두뇌가 낸 카드 초안. 차단 함수와 출처 확인을 지나야 카드가 된다
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CardDraft {
    pub kind: CardKind,
    /// 무엇에 대한 카드인가(짧은 이름)
    pub about: String,
    pub summary: String,
    pub sources: Vec<SourceDraft>,
    /// 곧 다룰 주제를 위해 미리 찾은 자료면 그 예측 번호(`next`의 1번부터)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<usize>,
}

/// 두뇌가 예측한, 이 글이 곧 다룰 주제(다음 문장이 아니라 다음 주제)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NextDraft {
    /// 짧은 이름
    pub topic: String,
    /// 왜 곧 다룰 것으로 보나(한두 문장)
    pub why: String,
    /// 그 주제를 쓸 때 본문에 나올 낱말(사용자가 쓰는 언어로). 적중을 이 낱말로 센다
    pub terms: Vec<String>,
}

/// 한 번에 받는 예측 수
pub const MAX_NEXT: usize = 2;

/// 차면 보내기의 날것 답
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Collected {
    pub cards: Vec<CardDraft>,
    /// 이번 호출에서 실제로 본 주소(웹 검색 결과, 학술 검색 결과). 여기 없는 주소를 댄 출처는 지어낸 것으로 본다
    pub seen: Vec<String>,
    /// 학술 색인에서 찾은 논문(확인할 때 다시 묻지 않게)
    pub papers: Vec<scholar::Paper>,
    /// 백과·책·통계에서 찾은 기록
    pub entries: Vec<reference::Entry>,
    /// 곧 다룰 주제 예측
    pub next: Vec<NextDraft>,
    pub usage: Usage,
}

/// 검토(반박): 사용자의 주장을 틀렸다고 가정하고 검토한다(기획서 원칙 "모든 주장은 틀렸다고 가정하고 검토한다").
///
/// 대화와 같은 규칙이다: 두뇌로 가는 것은 목적, 고정한 결정, 검토할 주장, 화면에 보인 맥락 항목뿐이다.
/// 답은 차단 함수를 지난다(반박은 문장을 고쳐 주는 것이 아니다). 초안 전체(`draft`)는 비교용이고 두뇌로 가지 않는다
#[derive(Debug, Clone, Default, Serialize)]
pub struct ReviewRequest {
    pub purpose: String,
    pub pins: Vec<String>,
    /// 검토할 주장(사람이 쓴 문장). 두뇌는 1번부터 번호로 가리킨다
    pub claims: Vec<String>,
    pub context: Vec<ContextPart>,
    /// 차단 함수 비교용. 두뇌로 가지 않는다
    #[serde(skip)]
    pub draft: String,
}

/// 반박의 종류(기획서: 반례, 숨은 전제, 다른 설명, 지나친 일반화, 모호한 정의)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PointKind {
    Counterexample,
    HiddenPremise,
    Alternative,
    Overgeneralization,
    VagueDefinition,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Point {
    pub kind: PointKind,
    pub text: String,
}

/// 주장 하나의 검토
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Critique {
    /// 주장 번호(1부터)
    pub claim: usize,
    /// 결정적인 반박을 찾지 못했다(견딘 주장)
    pub holds: bool,
    pub points: Vec<Point>,
    /// "이 주장이 맞으려면": 이 주장이 맞으려면 참이어야 하는 조건
    pub conditions: Vec<String>,
}

/// 검토의 날것 답
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Reviewed {
    pub critiques: Vec<Critique>,
    pub usage: Usage,
}

/// 차단 함수를 지난 검토
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Judged {
    /// 주장 번호마다 하나. 걸러서 남은 것이 없는 검토는 빠진다
    pub critiques: Vec<Critique>,
    /// 걸러 낸 글과 이유
    pub blocked: Vec<(String, BlockReason)>,
    pub usage: Usage,
}

/// 두뇌는 수집 스레드로 옮겨 다닌다(앱이 잠금 밖에서 부른다)
pub trait Brain: Send {
    /// 회사 이름. 사용량 기록의 `brain` 칸
    fn name(&self) -> &str;
    /// 모델 이름. 사용량 기록의 `model` 칸
    fn model(&self) -> &str;
    /// 차면 보내기. 날것의 답을 돌려준다. 밖에서는 [`collect`]로 부른다
    fn collect(&mut self, packet: &CollectPacket) -> Result<Collected, BrainError>;
    /// 그냥 물어보기. 날것의 답을 돌려준다. 밖에서는 [`ask`]로 부른다
    fn ask(&mut self, req: &AskRequest) -> Result<Reply, BrainError>;
    /// 써줘. 밖에서는 [`make`]로 부른다
    fn make(&mut self, req: &MakeRequest) -> Result<Made, BrainError>;
    /// 검토(반박). 밖에서는 [`review`]로 부른다
    fn review(&mut self, _req: &ReviewRequest) -> Result<Reviewed, BrainError> {
        Err(BrainError::Unavailable(
            "이 두뇌는 검토를 하지 않습니다".into(),
        ))
    }
    /// 블록(도표, 표, 인용). 밖에서는 [`make_block`]으로 부른다
    fn block(&mut self, _req: &block::BlockRequest) -> Result<block::BlockMade, BrainError> {
        Err(BrainError::Unavailable(
            "이 두뇌는 블록을 만들지 않습니다".into(),
        ))
    }
    /// 맥락 없이 읽기(글만으로 전해지는가). 밖에서는 [`reading::read`]로 부른다
    fn read(&mut self, _req: &reading::ReadRequest) -> Result<reading::ReadMade, BrainError> {
        Err(BrainError::Unavailable(
            "이 두뇌는 글을 읽지 않습니다".into(),
        ))
    }
    /// 쓸거리 추천. 밖에서는 확인까지 하는 [`suggest::suggest`]로 부른다
    fn suggest(
        &mut self,
        _req: &suggest::SuggestRequest,
    ) -> Result<suggest::SuggestMade, BrainError> {
        Err(BrainError::Unavailable(
            "이 두뇌는 쓸거리를 추천하지 않습니다".into(),
        ))
    }
    /// 같이 쓰기: 옆 칸에 쓸 한 문단. 쓰는 대로 지금까지의 글을 `on_text`로 알린다(흘려 주지 않는 회사면 다 쓴 뒤 한 번).
    /// 밖에서는 확인까지 하는 [`beside::beside`]로 부른다
    fn beside(
        &mut self,
        _req: &beside::BesideRequest,
        _on_text: &mut dyn FnMut(&str),
    ) -> Result<(String, Usage), BrainError> {
        Err(BrainError::Unavailable(
            "이 두뇌는 같이 쓰지 않습니다".into(),
        ))
    }
    /// 말로 자료원 관리. 제안만 낸다. 밖에서는 [`manage::manage`]로 부른다
    fn manage(&mut self, _req: &manage::ManageRequest) -> Result<manage::ManageMade, BrainError> {
        Err(BrainError::Unavailable(
            "이 두뇌는 자료 찾는 곳을 다루지 않습니다".into(),
        ))
    }
    /// 지난 부름에 든 양을 꺼낸다(실패했어도). 꺼내면 비운다. 답을 버려도 쓴 양은 세려고 둔다
    fn spent(&mut self) -> Usage {
        Usage::default()
    }
    /// 사진 블록의 그림. 이미지 모델만 한다. 밖에서는 [`make_block`]으로 부른다
    fn paint(&mut self, _prompt: &str) -> Result<block::Painted, BrainError> {
        Err(not_a_painter())
    }
}

pub(crate) fn not_a_painter() -> BrainError {
    BrainError::Unavailable(
        "이 모델은 그림을 만들지 않습니다. 설정에서 사진 모델을 골라 주세요".into(),
    )
}

/// 블록 만들기·고치기 + 근거 확인([`block::check`]). 빈 요청은 보내지 않는다
pub fn make_block(
    brain: &mut dyn Brain,
    req: &block::BlockRequest,
) -> Result<block::Checked, BrainError> {
    if req.instruction.trim().is_empty() {
        return Err(BrainError::Malformed("무엇을 만들지 적어 주세요".into()));
    }
    if req.kind == block::BlockKind::Photo {
        let prompt = block::paint_prompt(req);
        let painted = brain.paint(&prompt)?;
        let who = format!("{}/{}", brain.name(), brain.model());
        return Ok(block::check_picture(painted, &who, &prompt));
    }
    let made = brain.block(req)?;
    let mut checked = block::check(req.kind, &made.draft, &req.evidence);
    checked.usage = made.usage;
    Ok(checked)
}

/// 차단 함수를 지난 답
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Answer {
    pub verdict: Verdict,
    pub usage: Usage,
}

/// 출처 하나를 확인한다. 진짜는 [`scholar::Checker`](논문이면 색인: 있는가, 철회, 구절 / 아니면 [`verify::Verifier`]: 링크, 구절)
pub trait SourceCheck {
    fn check(&self, url: &str, quote: &str) -> Result<(), String>;

    /// 확인하고, 확인한 것(색인의 제목 등)을 돌려준다
    fn confirm(&self, url: &str, quote: &str) -> Result<Confirmed, String> {
        self.check(url, quote).map(|_| Confirmed::default())
    }

    /// 이번 호출의 학술 검색 결과. 확인할 때 색인에 다시 묻지 않게 기억해 둔다
    fn known(&self, _papers: &[scholar::Paper]) {}

    /// 이번 호출에서 백과·책·통계로 찾은 기록
    fn known_entries(&self, _entries: &[reference::Entry]) {}
}

/// 확인을 통과한 출처에 대해 알게 된 것
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Confirmed {
    /// 색인이 아는 제목("제목 (2023, 학술지)"). 있으면 두뇌가 댄 제목 대신 쓴다
    pub title: Option<String>,
    /// 숫자 확인에 더 쓸 수 있는 글(제목, 출판 연도)
    pub facts: String,
    /// 확인한 주소(논문이면 색인의 주소). 있으면 두뇌가 댄 주소 대신 쓴다
    pub url: Option<String>,
    /// 원래 기록의 줄. 있으면 두뇌가 옮긴 구절 대신 쓴다(통계: "2024: 0.748" → 나라와 지표 이름까지 있는 줄)
    pub quote: Option<String>,
}

/// 버린 카드와 그 이유
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum Dropped {
    /// 요약이 차단 함수에 걸렸다
    Guard { block: BlockReason },
    /// 확인을 통과한 출처가 하나도 없다
    NoSource { failures: Vec<SourceFailure> },
    /// 요약의 숫자가 확인한 인용 구절(과 논문 제목·연도)에 없다
    Numbers { missing: Vec<String> },
}

/// 화면에 말할 버린 까닭의 종류. 주소와 글은 싣지 않는다(자세한 것은 기록에 남는다)
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DropKind {
    /// 이미 카드가 있는 자료(앱이 가린다)
    Known,
    /// 사용자 글을 되풀이했다
    Echo,
    /// 요약이 너무 길다
    Long,
    /// 요약의 숫자가 출처에 없다
    Numbers,
    /// 옮긴 구절을 원문에서 찾지 못했다
    Quote,
    /// 쪽이 열리지 않았다
    Closed,
    /// 읽을 수 없는 형식(PDF 등)
    Format,
    /// 이번에 찾은 적이 없는 주소
    Unseen,
    /// 철회된 논문
    Retracted,
    /// 그 밖에 확인하지 못한 출처
    Unchecked,
}

impl Dropped {
    /// 출처가 여럿이면 첫 출처의 까닭
    pub fn kind(&self) -> DropKind {
        match self {
            Dropped::Guard {
                block: BlockReason::EchoesDraft { .. },
            } => DropKind::Echo,
            Dropped::Guard {
                block: BlockReason::TooLong { .. },
            } => DropKind::Long,
            Dropped::Numbers { .. } => DropKind::Numbers,
            Dropped::NoSource { failures } => {
                failures.first().map_or(DropKind::Unchecked, |f| f.kind())
            }
        }
    }
}

impl SourceFailure {
    /// 확인하는 쪽이 남긴 글로 가린다. 모르는 글이면 `Unchecked`
    pub fn kind(&self) -> DropKind {
        let has = |s: &str| self.why.contains(s);
        if self.why == UNSEEN {
            DropKind::Unseen
        } else if has("철회된 논문") {
            DropKind::Retracted
        } else if has(verify::NOT_OPEN) || has(verify::CUT_OFF) {
            // 구절이 초록에 없어 연 쪽이 막힌 것도 여기다
            DropKind::Closed
        } else if has(verify::UNREADABLE) {
            DropKind::Format
        } else if has("구절") || has("그 해와 값") {
            DropKind::Quote
        } else {
            DropKind::Unchecked
        }
    }
}

/// 두뇌가 이번에 본 적이 없는 주소를 댔다
const UNSEEN: &str = "이번 검색 결과에 없던 주소";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SourceFailure {
    pub url: String,
    pub why: String,
}

/// 차단 함수와 출처 확인을 지난 수집 결과
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Gathered {
    /// 남은 카드. 출처는 확인을 통과한 것만 남는다
    pub kept: Vec<CardDraft>,
    pub dropped: Vec<(CardDraft, Dropped)>,
    /// 차단 함수를 지난 예측. 남은 카드의 `next`는 이 목록의 번호(1부터)로 다시 매겼다
    pub next: Vec<NextDraft>,
    /// 버린 예측(차단 함수에 걸림)
    pub next_dropped: Vec<(NextDraft, BlockReason)>,
    pub usage: Usage,
}

/// 차면 보내기 + 차단 함수 + 출처 확인. `draft`는 초안 전체(비교용, 두뇌로 가지 않음)
///
/// 출처는 두 겹으로 거른다:
/// 1. 이번 호출에서 실제로 본 주소인가(두뇌가 지어낸 주소를 막는다)
/// 2. 링크가 열리고 인용 구절이 원문에 있는가(`check`)
pub fn collect(
    brain: &mut dyn Brain,
    packet: &CollectPacket,
    draft: &str,
    cfg: &GuardConfig,
    check: &dyn SourceCheck,
) -> Result<Gathered, BrainError> {
    let reply = brain.collect(packet)?;
    check.known(&reply.papers);
    check.known_entries(&reply.entries);
    let seen: Vec<String> = reply.seen.iter().map(|u| seen_key(u)).collect();
    let mut out = Gathered {
        usage: reply.usage,
        ..Default::default()
    };
    // 예측도 패널에 보이는 글이라 차단 함수를 지난다. 두뇌 번호(1부터) → 남은 번호
    let mut next_map: Vec<Option<usize>> = Vec::new();
    for n in reply.next {
        if out.next.len() >= MAX_NEXT || n.topic.trim().is_empty() || n.terms.is_empty() {
            next_map.push(None);
            continue;
        }
        let item = Item {
            kind: ItemKind::Info,
            text: format!("{} {}", n.topic.trim(), n.why.trim()),
        };
        match guard::filter(draft, vec![item], cfg).blocked.pop() {
            Some((_, block)) => {
                out.next_dropped.push((n, block));
                next_map.push(None);
            }
            None => {
                out.next.push(n);
                next_map.push(Some(out.next.len()));
            }
        }
    }
    for mut card in reply.cards {
        card.next = card
            .next
            .and_then(|i| i.checked_sub(1))
            .and_then(|i| next_map.get(i).copied().flatten());
        let item = Item {
            kind: item_kind(card.kind),
            text: card.summary.clone(),
        };
        if let Some((_, block)) = guard::filter(draft, vec![item], cfg).blocked.pop() {
            out.dropped.push((card, Dropped::Guard { block }));
            continue;
        }
        let mut failures = Vec::new();
        let mut good: Vec<SourceDraft> = Vec::new();
        // 숫자 확인에 쓸 글: 확인한 인용 구절과 논문 제목·연도
        let mut backed = String::new();
        for mut s in card.sources.clone() {
            let result = if !seen.contains(&seen_key(&s.url)) {
                Err(UNSEEN.to_string())
            } else {
                check.confirm(&s.url, &s.quote)
            };
            match result {
                Ok(c) if !good.iter().any(|g| seen_key(&g.url) == seen_key(&s.url)) => {
                    if let Some(t) = c.title {
                        s.title = t;
                    }
                    if let Some(u) = c.url {
                        s.url = u;
                    }
                    if let Some(q) = c.quote {
                        s.quote = q;
                    }
                    backed.push_str(&format!(" {} {}", s.quote, c.facts));
                    good.push(s);
                }
                // 같은 쪽의 다른 구절: 출처는 하나로 두되, 확인한 구절이니 숫자는 받친다
                Ok(_) => backed.push_str(&format!(" {}", s.quote)),
                Err(why) => failures.push(SourceFailure { url: s.url, why }),
            }
        }
        if good.is_empty() {
            out.dropped.push((card, Dropped::NoSource { failures }));
            continue;
        }
        let have = scholar::numbers(&backed);
        // 굵게 보이는 짧은 제목(about)도 요약처럼 확인한다
        let missing: Vec<String> = scholar::numbers(&format!("{} {}", card.about, card.summary))
            .into_iter()
            .filter(|n| !have.contains(n))
            .collect();
        if !missing.is_empty() {
            out.dropped.push((card, Dropped::Numbers { missing }));
            continue;
        }
        card.sources = good;
        out.kept.push(card);
    }
    Ok(out)
}

/// 차단 함수는 항목 종류를 쓰지 않지만, 기록에 남길 때 뜻이 맞게 옮긴다
fn item_kind(k: CardKind) -> ItemKind {
    match k {
        CardKind::Evidence => ItemKind::Evidence,
        CardKind::Counter => ItemKind::Counter,
        CardKind::Definition | CardKind::Related => ItemKind::Info,
    }
}

/// 같은 출처인지 비교할 꼴: 논문이면 번호(`doi:…`, `arxiv:…`, 주소 꼴이 달라도 같다), 아니면 [`same_page`]
pub fn seen_key(url: &str) -> String {
    scholar::paper_id(url)
        .map(|id| id.key())
        .unwrap_or_else(|| same_page(url))
}

/// 같은 쪽인지 비교할 꼴: 앞뒤 공백, `#` 뒤, 끝 `/`를 뗀다. 한글과 괄호는 글자로 적든 `%EB…`로 적든 같다.
/// 풀면 뜻이 달라지는 것(`%2F`, `%26` 등)은 풀지 않는다
pub fn same_page(url: &str) -> String {
    let u = url.trim();
    let u = u.split('#').next().unwrap_or(u);
    let u = url::Url::parse(u).map_or_else(|_| u.to_string(), String::from);
    let mut out: Vec<u8> = Vec::with_capacity(u.len());
    let mut rest = u.as_bytes();
    while let Some((&b, after)) = rest.split_first() {
        let hex = |i: usize| after.get(i).and_then(|c| char::from(*c).to_digit(16));
        match (b, hex(0), hex(1)) {
            (b'%', Some(a), Some(c)) => {
                let byte = (a * 16 + c) as u8;
                if byte <= b' ' || byte == 0x7f || b"/?#%&=+;:@".contains(&byte) {
                    out.extend(format!("%{byte:02X}").bytes());
                } else {
                    out.push(byte);
                }
                rest = &after[2..];
            }
            _ => {
                out.push(b);
                rest = after;
            }
        }
    }
    // 옛 한글 부호(EUC-KR)로 적은 주소는 풀 수 없다. 그대로 견준다
    let key = String::from_utf8(out).unwrap_or(u);
    key.trim_end_matches('/').to_string()
}

/// 그냥 물어보기 + 차단 함수
pub fn ask(
    brain: &mut dyn Brain,
    req: &AskRequest,
    cfg: &GuardConfig,
) -> Result<Answer, BrainError> {
    let reply = brain.ask(req)?;
    Ok(Answer {
        verdict: guard::filter(&req.draft, reply.items, cfg),
        usage: reply.usage,
    })
}

/// 검토 + 차단 함수. 반박과 조건을 하나씩 거른다(주장을 되풀이하거나 고쳐 쓴 글, 너무 긴 글).
/// 없는 번호, 같은 번호의 두 번째 검토, 남은 글이 없는 검토는 버린다
pub fn review(
    brain: &mut dyn Brain,
    req: &ReviewRequest,
    cfg: &GuardConfig,
) -> Result<Judged, BrainError> {
    let reply = brain.review(req)?;
    let mut out = Judged {
        usage: reply.usage,
        ..Default::default()
    };
    let mut pass = |kind: ItemKind, text: String| -> Option<String> {
        let mut v = guard::filter(&req.draft, vec![Item { kind, text }], cfg);
        if let Some((item, why)) = v.blocked.pop() {
            out.blocked.push((item.text, why));
            return None;
        }
        v.kept
            .pop()
            .map(|i| i.text)
            .filter(|t| !t.trim().is_empty())
    };
    let mut done: Vec<Critique> = Vec::new();
    for c in reply.critiques {
        if c.claim == 0 || c.claim > req.claims.len() || done.iter().any(|d| d.claim == c.claim) {
            continue;
        }
        let points: Vec<Point> = c
            .points
            .into_iter()
            .filter_map(|p| {
                pass(ItemKind::Counter, p.text).map(|text| Point { kind: p.kind, text })
            })
            .collect();
        let conditions: Vec<String> = c
            .conditions
            .into_iter()
            .filter_map(|t| pass(ItemKind::Check, t))
            .collect();
        // 반박이 모두 걸러졌으면 "견디지 못함"을 보여줄 근거가 없다
        if points.is_empty() && (conditions.is_empty() || !c.holds) {
            continue;
        }
        done.push(Critique {
            claim: c.claim,
            holds: c.holds,
            points,
            conditions,
        });
    }
    out.critiques = done;
    Ok(out)
}

/// 써줘 + 출처 확인. 빈 답은 형식 오류다(미리보기로 띄울 것이 없다).
///
/// 찾아 쓰기(`research`)면 출처마다 이번 검색 결과에 있던 주소인지, `check`(링크, 인용 구절)를 지나는지 본다.
/// 통과한 출처만 다시 번호를 매기고, 통과하지 못한 번호는 본문에서 `[확인 필요]`로 바꾼다.
/// 끝에 출처 목록(`[1] 제목, 주소`)을 붙인다. 목록도 넣는 글의 일부다(넣기 전에 사용자가 본다).
/// 고칠 글과 앞 미리보기에 이미 있던 번호, 주소, 저자·연도, 출처 목록은 그대로 둔다([`own::Own`])
pub fn make(
    brain: &mut dyn Brain,
    req: &MakeRequest,
    check: &dyn SourceCheck,
) -> Result<Made, BrainError> {
    if req.instruction.trim().is_empty() {
        return Err(BrainError::Malformed("무엇을 쓸지 적어 주세요".into()));
    }
    let mut made = brain.make(req)?;
    let raw = std::mem::take(&mut made.sources);
    let own = own::Own::of(req);
    // 두뇌의 새 번호 → `made.sources`의 몇 번째(1부터), 버리면 None. 찾지 않았으면 새 번호는 모두 확인 필요
    let mut map: Vec<Option<usize>> = Vec::new();
    if req.research {
        check.known(&made.papers);
        check.known_entries(&made.entries);
        let seen: Vec<String> = made.seen.iter().map(|u| seen_key(u)).collect();
        for mut s in raw {
            let key = seen_key(&s.url);
            let found = seen.contains(&key);
            let known = req.known.iter().find(|k| seen_key(&k.url) == key);
            // 이번에 다시 찾지 않았거나, 카드에서 가져와 구절을 비워 둔 자료
            if let Some(k) = known.filter(|_| !found || s.quote.trim().is_empty()) {
                s = k.clone();
            }
            let result = if found || known.is_some() {
                check.confirm(&s.url, &s.quote)
            } else {
                Err(UNSEEN.to_string())
            };
            match result {
                Ok(c) => match made
                    .sources
                    .iter()
                    .position(|k| seen_key(&k.url) == seen_key(&s.url))
                {
                    Some(i) => map.push(Some(i + 1)),
                    None => {
                        if let Some(t) = c.title {
                            s.title = t;
                        }
                        if let Some(u) = c.url {
                            s.url = u;
                        }
                        if let Some(q) = c.quote {
                            s.quote = q;
                        }
                        made.sources.push(s);
                        map.push(Some(made.sources.len()));
                    }
                },
                Err(why) => {
                    made.failures.push(SourceFailure { url: s.url, why });
                    map.push(None);
                }
            }
        }
    }
    if made.text.trim().is_empty() {
        return Err(BrainError::Malformed("빈 답이 왔습니다".into()));
    }
    made.text = own.settle(made.text.trim(), &map, &made.sources);
    if made.text.trim().is_empty() {
        return Err(BrainError::Malformed("빈 답이 왔습니다".into()));
    }
    Ok(made)
}

/// 확인하지 않은 출처 표시: 확인한 출처(`kept`의 `seen_key`) 밖의 주소는 `[확인 필요]`로 바꾸고,
/// 저자·연도 인용(`(김 외, 2020)`, `(Smith et al., 2020)`) 뒤에는 `[확인 필요]`를 붙인다
/// `own`(고칠 글, 앞 미리보기)에 표시 없이 있던 저자·연도는 그대로 둔다
fn unchecked_citations(text: &str, kept: &[String], own: &str) -> String {
    static CITE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let cite = CITE.get_or_init(|| {
        regex::Regex::new(r"(\([^()\n]{1,60}?,\s*(?:19|20)\d{2}[a-z]?\))(?:\[확인 필요\])*")
            .expect("정규식")
    });
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for r in yeobaek_core::doc::addresses(text) {
        if !is_kept(&text[r.clone()], kept) {
            out.push_str(&text[at..r.start]);
            out.push_str("[확인 필요]");
            at = r.end;
        }
    }
    out.push_str(&text[at..]);
    cite.replace_all(&out, |c: &regex::Captures| {
        let marked = format!("{}[확인 필요]", &c[1]);
        if own.contains(&c[1]) && !own.contains(&marked) {
            c[0].to_string()
        } else {
            marked
        }
    })
    .into_owned()
}

/// 확인한 주소인가. 주소가 한글로 끝나면 조사까지 읽었을 수 있어(`…/wiki/한국은`) 네 글자까지 떼어 본다
fn is_kept(url: &str, kept: &[String]) -> bool {
    let korean = |c: &(usize, char)| !c.1.is_ascii() && c.1.is_alphabetic();
    let cuts = url.char_indices().rev().take_while(korean).take(4);
    std::iter::once(url.len())
        .chain(cuts.map(|c| c.0))
        .any(|n| kept.contains(&seen_key(&url[..n])))
}

/// 글 속의 주소들. 뒤에 붙은 구두점은 뺀다
fn links(text: &str) -> impl Iterator<Item = &str> {
    yeobaek_core::doc::addresses(text).map(|r| &text[r])
}

/// 본문의 출처 번호를 바꾼다. 버린 번호는 `[확인 필요]`. `around`는 [`doc::marks`]와 같다
fn renumber(text: &str, around: &str, map: &[Option<usize>]) -> String {
    relabel(text, around, |n| {
        n.checked_sub(1)
            .and_then(|i| map.get(i).copied().flatten())
            .map_or(Cited::Lost, Cited::Number)
    })
}

/// 본문의 출처 번호마다 `label`이 정한 대로 적는다. `[2]`, `[1, 3]`, `[1][3]` 꼴을 읽는다. 코드 속의 번호는 그대로 둔다.
/// 한 대괄호의 번호가 모두 그대로면 대괄호도 적은 그대로 둔다
fn relabel(text: &str, around: &str, mut label: impl FnMut(usize) -> Cited) -> String {
    yeobaek_core::doc::replace_marks(text, around, |raw, ns| {
        let cited: Vec<(usize, Cited)> = ns.iter().map(|n| (*n, label(*n))).collect();
        if cited.iter().all(|(_, c)| *c == Cited::Keep) {
            return raw.to_string();
        }
        let mut new: Vec<String> = Vec::new();
        for (n, c) in cited {
            let one = match c {
                Cited::Keep => format!("[{n}]"),
                Cited::Number(m) => format!("[{m}]"),
                Cited::Inline(s) => s,
                Cited::Lost => continue,
            };
            if !new.contains(&one) {
                new.push(one);
            }
        }
        if new.is_empty() {
            new.push("[확인 필요]".into());
        }
        new.concat()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn review_filters_echoes_and_bad_claims() {
        let claims = vec![
            "긴 문맥에서 모델은 가운데에 놓인 정보를 거의 쓰지 못한다고 이 글은 주장한다."
                .to_string(),
            "그래서 중요한 정보는 늘 앞이나 뒤에 두어야 한다고 본다.".to_string(),
        ];
        let req = ReviewRequest {
            claims: claims.clone(),
            draft: claims.join(" "),
            ..Default::default()
        };
        let mut brain = mock::MockBrain::default();
        let judged = review(&mut brain, &req, &GuardConfig::default()).unwrap();
        assert_eq!(judged.critiques.len(), 2);
        let first = &judged.critiques[0];
        assert!(!first.holds);
        assert_eq!(first.points.len(), 1, "주장을 되풀이한 반박은 걸러진다");
        assert_eq!(first.points[0].kind, PointKind::Alternative);
        assert_eq!(judged.blocked.len(), 1);
        assert!(judged.critiques[1].holds);

        struct Odd;
        impl Brain for Odd {
            fn name(&self) -> &str {
                "odd"
            }
            fn model(&self) -> &str {
                "odd"
            }
            fn collect(&mut self, _: &CollectPacket) -> Result<Collected, BrainError> {
                unreachable!()
            }
            fn ask(&mut self, _: &AskRequest) -> Result<Reply, BrainError> {
                unreachable!()
            }
            fn make(&mut self, _: &MakeRequest) -> Result<Made, BrainError> {
                unreachable!()
            }
            fn review(&mut self, _: &ReviewRequest) -> Result<Reviewed, BrainError> {
                let c = |claim, holds, points: Vec<Point>| Critique {
                    claim,
                    holds,
                    points,
                    conditions: vec![],
                };
                let p = || Point {
                    kind: PointKind::Counterexample,
                    text: "반례가 있을 수 있습니다.".into(),
                };
                Ok(Reviewed {
                    critiques: vec![
                        c(0, false, vec![p()]),
                        c(3, false, vec![p()]),
                        c(1, false, vec![]),
                        c(2, false, vec![p()]),
                        c(2, true, vec![p()]),
                    ],
                    usage: Usage::default(),
                })
            }
        }
        let judged = review(&mut Odd, &req, &GuardConfig::default()).unwrap();
        // 없는 번호(0, 3), 남은 글이 없는 반박(1), 같은 번호의 두 번째(2)는 버린다
        assert_eq!(judged.critiques.len(), 1);
        assert_eq!(judged.critiques[0].claim, 2);
        assert!(!judged.critiques[0].holds);
    }
    use crate::mock::MockBrain;

    /// 링크와 구절 확인을 늘 통과시킨다(검색 결과 대조는 그대로 한다)
    struct Pass;
    impl SourceCheck for Pass {
        fn check(&self, _: &str, _: &str) -> Result<(), String> {
            Ok(())
        }
    }

    #[test]
    fn renumber_keeps_good_sources_and_marks_lost_ones() {
        let map = [Some(1), None, Some(2), Some(1)];
        assert_eq!(
            renumber("가[1]. 나[2]. 다[3]. 라[1, 4].", "", &map),
            "가[1]. 나[확인 필요]. 다[2]. 라[1]."
        );
        assert_eq!(
            renumber("[2][3] [9]", "", &map),
            "[확인 필요][2] [확인 필요]"
        );
        assert_eq!(
            renumber("[링크](주소) [확인 필요] [", "", &map),
            "[링크](주소) [확인 필요] ["
        );
    }

    #[test]
    fn citations_the_app_did_not_check_are_marked() {
        let map = [Some(1), None, Some(2)];
        // 범위·각주 꼴도 읽는다. 읽지 못하는 꼴은 출처 번호가 아니다
        assert_eq!(
            renumber("가[1-3]. 나[^2]. 다[2–3]", "", &map),
            "가[1][2]. 나[확인 필요]. 다[2]"
        );
        assert_eq!(renumber("[a-b] [3-1]", "", &map), "[a-b] [3-1]");
        let kept = vec![seen_key("https://ok.example/a")];
        assert_eq!(
            unchecked_citations(
                "보라 https://ok.example/a. 또 https://bad.example/x, 끝",
                &kept,
                ""
            ),
            "보라 https://ok.example/a. 또 [확인 필요], 끝"
        );
        assert_eq!(
            unchecked_citations(
                "앞선 연구(김 외, 2020)와 (Smith et al., 2019a). 2020년(올해)",
                &[],
                ""
            ),
            "앞선 연구(김 외, 2020)[확인 필요]와 (Smith et al., 2019a)[확인 필요]. 2020년(올해)"
        );
    }

    /// 찾아 쓰기: 지어낸 주소의 출처는 빠지고 그 번호는 [확인 필요]가 된다. 끝에 확인한 출처 목록이 붙는다
    #[test]
    fn research_make_keeps_only_checked_sources() {
        let mut b = MockBrain::from_model("http://127.0.0.1:9");
        let req = MakeRequest {
            instruction: "근거".into(),
            research: true,
            ..Default::default()
        };
        let made = make(&mut b, &req, &Pass).unwrap();
        assert_eq!(made.sources.len(), 1);
        assert_eq!(made.failures.len(), 1);
        assert_eq!(made.failures[0].url, "https://made.up.invalid/paper");
        assert!(made.text.contains("덜 쓰인다[1]."), "{}", made.text);
        assert!(made.text.contains("섞었다[확인 필요]."), "{}", made.text);
        assert!(
            made.text
                .ends_with("\n\n[1] 시험 자료, http://127.0.0.1:9/mock"),
            "{}",
            made.text
        );

        // 확인에 실패하면 출처가 하나도 남지 않고 목록도 붙지 않는다
        struct Fail;
        impl SourceCheck for Fail {
            fn check(&self, _: &str, _: &str) -> Result<(), String> {
                Err("열리지 않음".into())
            }
        }
        let made = make(&mut b, &req, &Fail).unwrap();
        assert!(made.sources.is_empty());
        assert!(!made.text.contains("[1]") && !made.text.contains("시험 자료"));
    }

    #[test]
    fn make_trims_and_refuses_empty_requests() {
        let mut b = MockBrain::default();
        let req = MakeRequest {
            instruction: "  ".into(),
            ..Default::default()
        };
        assert!(matches!(
            make(&mut b, &req, &Pass),
            Err(BrainError::Malformed(_))
        ));
        assert_eq!(b.calls, 0, "빈 요청은 두뇌를 부르지 않는다");
        let req = MakeRequest {
            instruction: "줄여".into(),
            target: Some(" 긴 문장 ".into()),
            ..Default::default()
        };
        let made = make(&mut b, &req, &Pass).unwrap();
        assert_eq!(made.text, "긴 문장 (줄여에 맞춰 다듬음)");
    }

    const DRAFT: &str = "대규모 언어 모델은 긴 문맥에서 앞부분의 정보를 잘 활용하지 못하는 경향이 있다.\n\n\
                         이 글은 그 원인을 위치 인코딩에서 찾는다.";

    /// 개발 순서 2단계 기준: 시험용 두뇌의 되풀이 항목이 전부 막힌다
    #[test]
    fn mock_echo_is_always_blocked_on_ask() {
        let mut b = MockBrain::default();
        let req = AskRequest {
            question: "이 문단 어때?".into(),
            context: vec![ContextPart {
                tag: "near".into(),
                body: DRAFT.into(),
            }],
            draft: DRAFT.into(),
            ..Default::default()
        };
        let v = ask(&mut b, &req, &GuardConfig::default()).unwrap().verdict;
        assert_eq!(v.blocked.len(), 1);
        assert_eq!(v.kept.len(), 2);
    }

    /// 정해 둔 카드를 내는 두뇌
    struct Canned(Collected);
    impl Brain for Canned {
        fn name(&self) -> &str {
            "canned"
        }
        fn model(&self) -> &str {
            "canned"
        }
        fn collect(&mut self, _: &CollectPacket) -> Result<Collected, BrainError> {
            Ok(self.0.clone())
        }
        fn ask(&mut self, _: &AskRequest) -> Result<Reply, BrainError> {
            unreachable!()
        }
        fn make(&mut self, _: &MakeRequest) -> Result<Made, BrainError> {
            unreachable!()
        }
    }

    fn card(summary: &str, url: &str, quote: &str) -> CardDraft {
        CardDraft {
            kind: CardKind::Evidence,
            about: "가운데 정보".into(),
            summary: summary.into(),
            sources: vec![SourceDraft {
                title: "두뇌가 지은 제목".into(),
                url: url.into(),
                quote: quote.into(),
            }],
            next: None,
        }
    }

    /// "75도에서 52도로"처럼 앞뒤를 견준 카드는 한 쪽에서 구절 둘을 댄다
    #[test]
    fn a_second_quote_from_the_same_page_backs_its_numbers() {
        struct Page;
        impl SourceCheck for Page {
            fn check(&self, _: &str, quote: &str) -> Result<(), String> {
                if quote.contains("30") {
                    return Err("원문에 없는 구절".into());
                }
                Ok(())
            }
        }
        let url = "https://example.org/roof";
        let mut two = card(
            "검은 지붕은 75도, 흰 지붕은 52도였다.",
            url,
            "a black roof reached 75 degrees",
        );
        let mut second = two.sources[0].clone();
        second.url = format!("{url}#white");
        second.quote = "the white roof stayed at 52 degrees".into();
        two.sources.push(second);
        // 확인하지 못한 구절의 숫자는 받치지 않는다
        let mut bad = two.clone();
        bad.summary = "검은 지붕은 75도, 흰 지붕은 30도였다.".into();
        bad.sources[1].quote = "the white roof stayed at 30 degrees".into();
        let mut b = Canned(Collected {
            cards: vec![two, bad],
            seen: vec![url.into()],
            ..Default::default()
        });
        let g = collect(
            &mut b,
            &CollectPacket::default(),
            DRAFT,
            &GuardConfig::default(),
            &Page,
        )
        .unwrap();
        assert_eq!(g.kept.len(), 1, "{:?}", g.dropped);
        assert_eq!(g.kept[0].sources.len(), 1, "출처는 하나로 둔다");
        assert_eq!(
            g.dropped[0].1,
            Dropped::Numbers {
                missing: vec!["30".into()]
            }
        );
    }

    /// 10-2 기준: 논문 출처는 색인으로 확인(주소 꼴이 달라도 같은 논문), 철회 논문은 버림,
    /// 요약의 숫자는 인용 구절(과 논문 제목·연도)에 있어야 함, 출처 제목은 색인의 것으로
    #[test]
    fn collect_checks_papers_retractions_and_numbers() {
        let quote =
            "performance is often highest when relevant information occurs at the beginning";
        let cards = vec![
            // 검색 결과는 abs 주소, 카드는 pdf 주소: 같은 논문
            card(
                "2023년 연구에서 처음에 둔 정보가 가장 잘 쓰였다.",
                "https://arxiv.org/pdf/2307.03172v2",
                quote,
            ),
            card(
                "정확도가 35% 떨어졌다.",
                "https://arxiv.org/abs/2307.03172",
                quote,
            ),
            card(
                "철회된 결과를 근거로 든다.",
                "https://doi.org/10.1234/bad",
                "this result was later retracted by the journal",
            ),
            card(
                "검색하지 않은 논문.",
                "https://doi.org/10.1162/tacl_a_00638",
                "performance can degrade significantly",
            ),
        ];
        let mut b = Canned(Collected {
            cards,
            seen: vec![
                "https://arxiv.org/abs/2307.03172".into(),
                "https://doi.org/10.1234/bad".into(),
            ],
            ..Default::default()
        });
        let check = scholar::Checker::new(
            verify::Verifier::allowing_local().unwrap(),
            scholar::tests::known(),
        );
        let g = collect(
            &mut b,
            &CollectPacket::default(),
            DRAFT,
            &GuardConfig::default(),
            &check,
        )
        .unwrap();

        assert_eq!(g.kept.len(), 1, "{:?}", g.dropped);
        assert_eq!(
            g.kept[0].sources[0].title,
            "Lost in the Middle: How Language Models Use Long Contexts (2023, TACL 2024)"
        );
        let reasons: Vec<&Dropped> = g.dropped.iter().map(|(_, d)| d).collect();
        assert_eq!(
            reasons[0],
            &Dropped::Numbers {
                missing: vec!["35".into()]
            }
        );
        match reasons[1] {
            Dropped::NoSource { failures } => {
                assert!(failures[0].why.starts_with("철회된 논문"), "{failures:?}")
            }
            d => panic!("{d:?}"),
        }
        let kinds: Vec<_> = reasons.iter().map(|d| d.kind()).collect();
        assert_eq!(
            kinds,
            [DropKind::Numbers, DropKind::Retracted, DropKind::Unseen]
        );
        match reasons[2] {
            Dropped::NoSource { failures } => {
                assert_eq!(failures[0].why, "이번 검색 결과에 없던 주소")
            }
            d => panic!("{d:?}"),
        }
    }

    fn mock_collect(page: &str) -> Gathered {
        let base = crate::verify::tests::serve(vec![
            ("/mock", 200, "text/html", page.into()),
            ("/mock-next", 200, "text/html", page.into()),
        ]);
        let mut b = MockBrain::from_model(&base);
        let packet = CollectPacket {
            recent: vec![DRAFT.into()],
            ..Default::default()
        };
        let check = verify::Verifier::allowing_local().unwrap();
        collect(&mut b, &packet, DRAFT, &GuardConfig::default(), &check).unwrap()
    }

    /// 6단계 기준: 되풀이 카드는 차단 함수가, 지어낸 주소는 출처 확인이 막는다
    #[test]
    fn collect_keeps_only_cards_with_checked_sources() {
        let g = mock_collect(&format!("<p>{}.</p>", mock::MOCK_QUOTE));
        assert_eq!(g.kept.len(), 2);
        assert_eq!(g.kept[0].kind, CardKind::Evidence);
        // 예측한 주제의 카드는 남은 예측 번호를 단다
        assert_eq!(g.next.len(), 1);
        assert_eq!(g.kept[1].next, Some(1));
        assert_eq!(g.dropped.len(), 2);
        assert!(matches!(g.dropped[0].1, Dropped::Guard { .. }));
        assert_eq!(g.dropped[0].1.kind(), DropKind::Echo);
        match &g.dropped[1].1 {
            Dropped::NoSource { failures } => {
                assert!(failures[0].why.contains("검색 결과에 없던"));
                assert_eq!(
                    g.dropped[1].0.sources.len(),
                    1,
                    "버린 카드의 출처도 기록에 남는다"
                );
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(g.usage.searches, 1);
    }

    #[test]
    fn collect_drops_cards_whose_quote_is_not_in_the_page() {
        let g = mock_collect("<p>전혀 다른 내용의 쪽입니다.</p>");
        assert!(g.kept.is_empty());
        let Dropped::NoSource { failures } = &g.dropped[0].1 else {
            panic!("{:?}", g.dropped[0].1)
        };
        assert!(failures[0].why.contains("원문에 없습니다"), "{failures:?}");
    }

    #[test]
    fn predictions_pass_the_guard_and_cards_follow_their_numbers() {
        let n = |topic: &str, terms: &[&str]| NextDraft {
            topic: topic.into(),
            why: "목적에 있는데 아직 안 다뤘습니다.".into(),
            terms: terms.iter().map(|t| t.to_string()).collect(),
        };
        let mut c = card(
            "다음 주제의 자료입니다.",
            "https://a.example/next",
            "구절이 여기 있다",
        );
        c.next = Some(3);
        let mut lost = card(
            "지워진 예측의 자료입니다.",
            "https://a.example/lost",
            "구절이 여기 있다",
        );
        lost.next = Some(1);
        let mut b = Canned(Collected {
            cards: vec![c, lost],
            seen: vec![
                "https://a.example/next".into(),
                "https://a.example/lost".into(),
            ],
            next: vec![
                n(DRAFT, &["주제"]), // 초안을 되풀이 → 버림
                n("빈 낱말", &[]),   // 낱말 없음 → 버림
                n("위치 인코딩", &["위치", "인코딩"]),
                n("셋째", &["넘침"]),
                n("넷째", &["넘침"]),
            ],
            ..Default::default()
        });
        let g = collect(
            &mut b,
            &CollectPacket::default(),
            DRAFT,
            &GuardConfig::default(),
            &Pass,
        )
        .unwrap();
        let topics: Vec<_> = g.next.iter().map(|n| n.topic.as_str()).collect();
        assert_eq!(topics, vec!["위치 인코딩", "셋째"], "많아야 둘");
        assert_eq!(g.next_dropped.len(), 1);
        assert_eq!(g.kept[0].next, Some(1), "3번 → 남은 목록의 1번");
        assert_eq!(
            g.kept[1].next, None,
            "버린 예측을 가리키던 카드는 그냥 카드"
        );
    }

    #[test]
    fn mock_without_address_collects_nothing() {
        let mut b = MockBrain::default();
        let g = collect(
            &mut b,
            &CollectPacket::default(),
            DRAFT,
            &GuardConfig::default(),
            &verify::Verifier::new().unwrap(),
        )
        .unwrap();
        assert!(g.kept.is_empty() && g.dropped.is_empty());
    }

    #[test]
    fn same_page_ignores_fragment_and_trailing_slash() {
        assert_eq!(
            same_page(" https://a.example/x/#top "),
            "https://a.example/x"
        );
        assert_eq!(same_page("https://a.example/"), "https://a.example");
    }

    /// 검색 결과와 두뇌가 같은 주소를 다르게 적어도 같은 쪽이다
    #[test]
    fn same_page_reads_korean_and_brackets_either_way() {
        let page = same_page("https://ko.wikipedia.org/wiki/배_(과일)");
        for same in [
            "https://ko.wikipedia.org/wiki/%EB%B0%B0_(%EA%B3%BC%EC%9D%BC)",
            "https://ko.wikipedia.org/wiki/%eb%b0%b0_%28%ea%b3%bc%ec%9d%bc%29",
            "https://KO.wikipedia.org/wiki/배_(과일)#역사",
        ] {
            assert_eq!(same_page(same), page, "{same}");
        }
        for other in [
            ("https://a.kr/배", "https://a.kr/배_(과일)"),
            ("https://a.kr/a%2Fb", "https://a.kr/a/b"),
            ("https://a.kr/?q=a%26b=1", "https://a.kr/?q=a&b=1"),
            ("https://a.kr/%2541", "https://a.kr/%41"),
            ("https://a.kr/%B9%E8", "https://a.kr/%B9%E9"),
        ] {
            assert_ne!(same_page(other.0), same_page(other.1), "{other:?}");
        }
        assert_eq!(same_page("주소 아님/"), "주소 아님");
    }

    #[test]
    fn checked_korean_addresses_stay_in_the_text() {
        let kept = [
            "https://ko.wikipedia.org/wiki/%EB%B0%B0_(%EA%B3%BC%EC%9D%BC)",
            "https://a.kr/wiki/한국",
        ]
        .map(seen_key);
        let text = "배(https://ko.wikipedia.org/wiki/배_(과일))와 https://a.kr/wiki/한국은 맞다.";
        assert_eq!(unchecked_citations(text, &kept, ""), text);
        assert_eq!(
            unchecked_citations(
                "https://ko.wikipedia.org/wiki/배_(탈것)를, https://한글.kr/가. 끝",
                &kept,
                ""
            ),
            "[확인 필요]를, [확인 필요]. 끝"
        );
    }
}
