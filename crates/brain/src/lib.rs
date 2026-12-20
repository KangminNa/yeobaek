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

pub mod anthropic;
pub mod config;
pub mod keys;
pub mod mock;
pub mod proxy;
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
    pub usage: Usage,
}

/// 맥락 항목 하나. `tag`는 두뇌에게 보내는 이름(`near`, `cards` 등), `body`는 그대로 보내는 글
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
}

impl Usage {
    pub fn add(&mut self, other: &Usage) {
        self.input += other.input;
        self.output += other.output;
        self.cache_read += other.cache_read;
        self.searches += other.searches;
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
}

/// 차면 보내기의 날것 답
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Collected {
    pub cards: Vec<CardDraft>,
    /// 이번 호출에서 실제로 본 주소(웹 검색 결과 등). 여기 없는 주소를 댄 출처는 지어낸 것으로 본다
    pub seen: Vec<String>,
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
}

/// 차단 함수를 지난 답
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Answer {
    pub verdict: Verdict,
    pub usage: Usage,
}

/// 출처 하나를 확인한다. 진짜는 [`verify::Verifier`](링크가 열리는가, 인용 구절이 원문에 있는가)
pub trait SourceCheck {
    fn check(&self, url: &str, quote: &str) -> Result<(), String>;
}

/// 버린 카드와 그 이유
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum Dropped {
    /// 요약이 차단 함수에 걸렸다
    Guard { block: BlockReason },
    /// 확인을 통과한 출처가 하나도 없다
    NoSource { failures: Vec<SourceFailure> },
}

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
    let seen: Vec<String> = reply.seen.iter().map(|u| same_page(u)).collect();
    let mut out = Gathered {
        usage: reply.usage,
        ..Default::default()
    };
    for mut card in reply.cards {
        let item = Item {
            kind: item_kind(card.kind),
            text: card.summary.clone(),
        };
        if let Some((_, block)) = guard::filter(draft, vec![item], cfg).blocked.pop() {
            out.dropped.push((card, Dropped::Guard { block }));
            continue;
        }
        let mut failures = Vec::new();
        let mut good = Vec::new();
        for s in card.sources.clone() {
            let why = if !seen.contains(&same_page(&s.url)) {
                Some("이번 검색 결과에 없던 주소".to_string())
            } else {
                check.check(&s.url, &s.quote).err()
            };
            match why {
                None if !good.iter().any(|g: &SourceDraft| g.url == s.url) => good.push(s),
                None => {}
                Some(why) => failures.push(SourceFailure { url: s.url, why }),
            }
        }
        if good.is_empty() {
            out.dropped.push((card, Dropped::NoSource { failures }));
        } else {
            card.sources = good;
            out.kept.push(card);
        }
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

/// 같은 쪽인지 비교할 꼴: 앞뒤 공백, `#` 뒤, 끝 `/`를 뗀다
pub fn same_page(url: &str) -> String {
    let u = url.trim();
    let u = u.split('#').next().unwrap_or(u);
    u.trim_end_matches('/').to_string()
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

/// 써줘 + 출처 확인. 빈 답은 형식 오류다(미리보기로 띄울 것이 없다).
///
/// 찾아 쓰기(`research`)면 출처마다 이번 검색 결과에 있던 주소인지, `check`(링크, 인용 구절)를 지나는지 본다.
/// 통과한 출처만 1번부터 다시 번호를 매기고, 통과하지 못한 번호는 본문에서 `[확인 필요]`로 바꾼다.
/// 끝에 출처 목록(`[1] 제목, 주소`)을 붙인다. 목록도 넣는 글의 일부다(넣기 전에 사용자가 본다)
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
    if !req.research {
        made.text = made.text.trim().to_string();
    } else {
        let seen: Vec<String> = made.seen.iter().map(|u| same_page(u)).collect();
        // 두뇌 번호(1부터) → 새 번호(1부터), 버리면 None
        let mut map: Vec<Option<usize>> = Vec::new();
        for s in raw {
            let why = if !seen.contains(&same_page(&s.url)) {
                Some("이번 검색 결과에 없던 주소".to_string())
            } else {
                check.check(&s.url, &s.quote).err()
            };
            match why {
                None => match made
                    .sources
                    .iter()
                    .position(|k| same_page(&k.url) == same_page(&s.url))
                {
                    Some(i) => map.push(Some(i + 1)),
                    None => {
                        made.sources.push(s);
                        map.push(Some(made.sources.len()));
                    }
                },
                Some(why) => {
                    made.failures.push(SourceFailure { url: s.url, why });
                    map.push(None);
                }
            }
        }
        let mut text = renumber(made.text.trim(), &map);
        if !made.sources.is_empty() {
            text.push_str("\n\n");
            let list: Vec<String> = made
                .sources
                .iter()
                .enumerate()
                .map(|(i, s)| format!("[{}] {}, {}", i + 1, s.title.trim(), s.url.trim()))
                .collect();
            text.push_str(&list.join("\n"));
        }
        made.text = text;
    }
    if made.text.trim().is_empty() {
        return Err(BrainError::Malformed("빈 답이 왔습니다".into()));
    }
    Ok(made)
}

/// 본문의 출처 번호를 바꾼다. `[2]`, `[1, 3]`, `[1][3]` 꼴을 읽는다. 버린 번호는 `[확인 필요]`
fn renumber(text: &str, map: &[Option<usize>]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find(']') else {
            out.push_str(&rest[open..]);
            return out;
        };
        let inner = &after[..close];
        let nums: Option<Vec<usize>> = inner
            .split(',')
            .map(|n| n.trim().parse::<usize>().ok())
            .collect();
        match nums {
            Some(ns) if !inner.trim().is_empty() => {
                let mut new: Vec<usize> = Vec::new();
                let mut lost = false;
                for n in ns {
                    match n.checked_sub(1).and_then(|i| map.get(i).copied().flatten()) {
                        Some(m) if !new.contains(&m) => new.push(m),
                        Some(_) => {}
                        None => lost = true,
                    }
                }
                for m in &new {
                    out.push_str(&format!("[{m}]"));
                }
                if lost && new.is_empty() {
                    out.push_str("[확인 필요]");
                }
            }
            _ => {
                out.push('[');
                out.push_str(inner);
                out.push(']');
            }
        }
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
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
            renumber("가[1]. 나[2]. 다[3]. 라[1, 4].", &map),
            "가[1]. 나[확인 필요]. 다[2]. 라[1]."
        );
        assert_eq!(renumber("[2][3] [9]", &map), "[확인 필요][2] [확인 필요]");
        assert_eq!(
            renumber("[링크](주소) [확인 필요] [", &map),
            "[링크](주소) [확인 필요] ["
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

    fn mock_collect(page: &str) -> Gathered {
        let base = crate::verify::tests::serve(vec![("/mock", 200, "text/html", page.into())]);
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
        assert_eq!(g.kept.len(), 1);
        assert_eq!(g.kept[0].kind, CardKind::Evidence);
        assert_eq!(g.dropped.len(), 2);
        assert!(matches!(g.dropped[0].1, Dropped::Guard { .. }));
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
    }
}
