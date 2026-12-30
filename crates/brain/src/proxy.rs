//! 모델 프록시. 모든 모델 호출이 지나는 한 출구다.
//!
//! 하는 일:
//! - 역할마다 정한 회사·모델로 요청을 보낸다.
//! - 패널 답을 차단 함수에 넘긴다([`crate::ask`], [`crate::collect`]).
//! - 회사·모델별 사용량을 [`UsageSink`]에 남긴다.
//!
//! 하지 않는 일: 실패했을 때 다른 모델로 넘기기. 비용을 내는 곳과 데이터 경로가 바뀌므로 묻는다.
//! 하루 한도([`crate::config::Budget`])는 자동 수집에만 걸린다. 오늘 쓴 양을 아는 쪽(앱)이 부르기 전에 확인한다.

use std::fmt;

use serde::Deserialize;
use yeobaek_core::guard::GuardConfig;

use crate::anthropic::AnthropicBrain;
use crate::cli::Cli;
use crate::engine::Engine;
use crate::google::Google;
use crate::keys::OsKeychain;
use crate::lookup::Looker;
use crate::mock::MockBrain;
use crate::openai::OpenAi;
use crate::tools::{self, Codex, Gemini};
use crate::{
    Answer, AskRequest, Brain, BrainError, CollectPacket, Gathered, Judged, Made, MakeRequest,
    ReviewRequest, SourceCheck, Usage,
};

pub const DEFAULT_MODEL: &str = "anthropic/claude-opus-5-5";

/// 역할. 도표, 사진은 그 기능을 만드는 단계에서 더한다
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// 패널 대화, 터미널 `ask`
    Chat,
    /// 차면 보내기
    Auto,
    /// 써줘
    Make,
}

/// `"회사/모델"`. 설정 파일의 `[models]` 값
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelRef {
    pub provider: String,
    pub model: String,
}

impl ModelRef {
    pub fn parse(s: &str) -> Result<Self, BrainError> {
        match s.trim().split_once('/') {
            Some((p, m)) if !p.is_empty() && !m.is_empty() => Ok(Self {
                provider: p.to_string(),
                model: m.to_string(),
            }),
            _ => Err(BrainError::Unavailable(format!(
                "모델은 \"회사/모델\" 꼴로 적습니다: {s:?}"
            ))),
        }
    }

    /// 이 참조로 두뇌를 만든다. 모르는 회사면 실패한다(다른 회사로 바꾸지 않는다)
    pub fn connect(&self) -> Result<Box<dyn Brain>, BrainError> {
        match self.provider.as_str() {
            "anthropic" => Ok(Box::new(AnthropicBrain::connect(&self.model, &OsKeychain)?)),
            "openai" => Ok(Box::new(Engine(OpenAi::connect(&self.model, &OsKeychain)?))),
            "google" => Ok(Box::new(Engine(Google::connect(&self.model, &OsKeychain)?))),
            "claude-code" => Ok(Box::new(Engine(Cli::new(&self.model)))),
            "mock" => Ok(Box::new(MockBrain::from_model(&self.model))),
            tools::CODEX => Ok(Box::new(Engine(Looker::new(Codex::new(&self.model))?))),
            tools::GEMINI => Ok(Box::new(Engine(Looker::new(Gemini::new(&self.model))?))),
            // 사용자가 더한 연결
            other => crate::links::connect(other, &self.model, &OsKeychain),
        }
    }
}

impl fmt::Display for ModelRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.provider, self.model)
    }
}

/// 설정 파일 `[models]`. 비어 있으면 기본값
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(default)]
pub struct Models {
    pub chat: String,
    pub auto: String,
    pub make: String,
    /// 사진 블록. 비어 있으면 고르지 않았다(그림 모델은 회사 목록에서 고른다)
    pub photo: String,
}

impl Default for Models {
    fn default() -> Self {
        Self {
            chat: DEFAULT_MODEL.into(),
            auto: DEFAULT_MODEL.into(),
            make: DEFAULT_MODEL.into(),
            photo: String::new(),
        }
    }
}

/// 사용량을 받는 곳. 날짜를 정하고 저장하는 일은 받는 쪽이 한다(두뇌는 시계를 모른다)
pub trait UsageSink {
    fn record(&mut self, brain: &str, model: &str, usage: &Usage) -> Result<(), String>;
}

/// 사용량을 버리는 곳. 시험용
pub struct NoUsage;

impl UsageSink for NoUsage {
    fn record(&mut self, _: &str, _: &str, _: &Usage) -> Result<(), String> {
        Ok(())
    }
}

/// 프록시를 지난 답. 어느 두뇌가 답했는지 함께 돌려준다
#[derive(Debug, Clone)]
pub struct Routed<T = Answer> {
    pub answer: T,
    pub brain: String,
    pub model: String,
}

pub struct Proxy {
    chat: Box<dyn Brain>,
    auto: Box<dyn Brain>,
    make: Box<dyn Brain>,
    guard: GuardConfig,
}

impl Proxy {
    pub fn connect(models: &Models) -> Result<Self, BrainError> {
        Ok(Self::with_brains(
            ModelRef::parse(&models.chat)?.connect()?,
            ModelRef::parse(&models.auto)?.connect()?,
            ModelRef::parse(&models.make)?.connect()?,
        ))
    }

    /// 한 역할만 쓸 프록시. 다른 역할의 연결이 실패해도(키 없음 등) 이 역할은 쓸 수 있게 한다.
    /// 모든 자리에 그 역할의 모델을 둔다
    pub fn connect_role(models: &Models, role: Role) -> Result<Self, BrainError> {
        let m = ModelRef::parse(match role {
            Role::Chat => &models.chat,
            Role::Auto => &models.auto,
            Role::Make => &models.make,
        })?;
        Ok(Self::with_brains(m.connect()?, m.connect()?, m.connect()?))
    }

    pub fn with_brains(chat: Box<dyn Brain>, auto: Box<dyn Brain>, make: Box<dyn Brain>) -> Self {
        Self {
            chat,
            auto,
            make,
            guard: GuardConfig::default(),
        }
    }

    pub fn brain(&self, role: Role) -> &dyn Brain {
        match role {
            Role::Chat => self.chat.as_ref(),
            Role::Auto => self.auto.as_ref(),
            Role::Make => self.make.as_ref(),
        }
    }

    /// 그냥 물어보기. 차단 함수를 지나고, 사용량을 남긴다
    pub fn ask(
        &mut self,
        req: &AskRequest,
        sink: &mut dyn UsageSink,
    ) -> Result<Routed, BrainError> {
        let run = |b: &mut dyn Brain| crate::ask(b, req, &self.guard);
        counted(self.chat.as_mut(), sink, |a| a.usage, run)
    }

    /// 써줘. 차단 함수를 지나지 않는다(미리보기 → 넣기 → 작성 출처를 지난다).
    /// 찾아 쓰기면 출처가 `check`를 지난다. 사용량을 남긴다
    pub fn make(
        &mut self,
        req: &MakeRequest,
        check: &dyn SourceCheck,
        sink: &mut dyn UsageSink,
    ) -> Result<Routed<Made>, BrainError> {
        let run = |b: &mut dyn Brain| crate::make(b, req, check);
        counted(self.make.as_mut(), sink, |a| a.usage, run)
    }

    /// 블록. 써줘 두뇌로 부른다(사용자가 부른 것). 숫자와 인용은 근거와 맞춰 보고, 사용량을 남긴다
    pub fn block(
        &mut self,
        req: &crate::block::BlockRequest,
        sink: &mut dyn UsageSink,
    ) -> Result<Routed<crate::block::Checked>, BrainError> {
        let run = |b: &mut dyn Brain| crate::make_block(b, req);
        counted(self.make.as_mut(), sink, |a| a.usage, run)
    }

    /// 검토(반박). 자동 수집 두뇌로 부른다(검토 보기를 켜면 멈출 때 돈다). 차단 함수를 지나고, 사용량을 남긴다
    pub fn review(
        &mut self,
        req: &ReviewRequest,
        sink: &mut dyn UsageSink,
    ) -> Result<Routed<Judged>, BrainError> {
        let run = |b: &mut dyn Brain| crate::review(b, req, &self.guard);
        counted(self.auto.as_mut(), sink, |a| a.usage, run)
    }

    /// 맥락 없이 읽기(글만으로 전해지는가). 대화 두뇌로 부른다(사용자가 부를 때만). 차단 함수를 지나고, 사용량을 남긴다
    pub fn read(
        &mut self,
        req: &crate::reading::ReadRequest,
        sink: &mut dyn UsageSink,
    ) -> Result<Routed<crate::reading::Reading>, BrainError> {
        let run = |b: &mut dyn Brain| crate::reading::read(b, req, &self.guard);
        counted(self.chat.as_mut(), sink, |a| a.usage, run)
    }

    /// 쓸거리 추천과 그 글. `auto`면 자동 수집 두뇌, 아니면(사용자가 눌렀으면) 써줘 두뇌
    pub fn suggest(
        &mut self,
        req: &crate::suggest::SuggestRequest,
        auto: bool,
        sink: &mut dyn UsageSink,
    ) -> Result<Routed<crate::suggest::Suggestions>, BrainError> {
        let brain = if auto {
            self.auto.as_mut()
        } else {
            self.make.as_mut()
        };
        let run = |b: &mut dyn Brain| crate::suggest::suggest(b, req, &self.guard);
        counted(brain, sink, |a| a.usage, run)
    }

    /// 같이 쓰기. 저절로 도는 일이라 자동 수집 두뇌로 부른다. `on_text`는 쓰는 중인 글(확인 전)
    pub fn beside(
        &mut self,
        req: &crate::beside::BesideRequest,
        on_text: &mut dyn FnMut(&str),
        sink: &mut dyn UsageSink,
    ) -> Result<Routed<crate::beside::Beside>, BrainError> {
        let run = |b: &mut dyn Brain| crate::beside::beside(b, req, &self.guard, on_text);
        counted(self.auto.as_mut(), sink, |a| a.usage, run)
    }

    /// 말로 자료원 관리. 대화 두뇌로 부르고 제안만 돌려준다
    pub fn manage(
        &mut self,
        req: &crate::manage::ManageRequest,
        sink: &mut dyn UsageSink,
    ) -> Result<Routed<crate::manage::Plan>, BrainError> {
        let run = |b: &mut dyn Brain| crate::manage::manage(b, req);
        counted(self.chat.as_mut(), sink, |a| a.usage, run)
    }

    /// 차면 보내기. `draft`는 차단 함수의 비교용이고 두뇌로 가지 않는다.
    /// 카드 요약은 차단 함수를, 출처는 `check`를 지난다
    pub fn collect(
        &mut self,
        packet: &CollectPacket,
        draft: &str,
        check: &dyn SourceCheck,
        sink: &mut dyn UsageSink,
    ) -> Result<Routed<Gathered>, BrainError> {
        let run = |b: &mut dyn Brain| crate::collect(b, packet, draft, &self.guard, check);
        counted(self.auto.as_mut(), sink, |a| a.usage, run)
    }
}

/// 두뇌를 부르고 든 양을 남긴다. 실패한 부름도 쓴 만큼 남긴다: 답을 버려도 하루 한도에서는 빠져야 한다.
/// 사용량 기록이 실패해도 답은 돌려준다. 이미 돈을 낸 답을 버리지 않는다. 실패는 표준 오류로 알린다
pub fn counted<T>(
    brain: &mut dyn Brain,
    sink: &mut dyn UsageSink,
    usage: impl FnOnce(&T) -> Usage,
    run: impl FnOnce(&mut dyn Brain) -> Result<T, BrainError>,
) -> Result<Routed<T>, BrainError> {
    // 앞 부름의 것이 남아 있으면 버린다(그때 이미 셌다)
    brain.spent();
    let result = run(brain);
    let used = match &result {
        Ok(answer) => usage(answer),
        Err(_) => brain.spent(),
    };
    // 부르기 전에 실패한 것(연결 안 됨 등)은 남길 것이 없다
    if (result.is_ok() || used != Usage::default())
        && let Err(e) = sink.record(brain.name(), brain.model(), &used)
    {
        eprintln!("사용량을 기록하지 못했습니다: {e}");
    }
    Ok(Routed {
        answer: result?,
        brain: brain.name().to_string(),
        model: brain.model().to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Recorded(Vec<(String, String, Usage)>);

    impl UsageSink for Recorded {
        fn record(&mut self, brain: &str, model: &str, usage: &Usage) -> Result<(), String> {
            self.0.push((brain.into(), model.into(), *usage));
            Ok(())
        }
    }

    fn mock_proxy() -> Proxy {
        Proxy::connect(&Models {
            chat: "mock/echo".into(),
            auto: "mock/echo".into(),
            make: "mock/echo".into(),
            photo: String::new(),
        })
        .unwrap()
    }

    #[test]
    fn parses_model_ref() {
        let m = ModelRef::parse("anthropic/claude-opus-5-5").unwrap();
        assert_eq!(m.provider, "anthropic");
        assert_eq!(m.model, "claude-opus-5-5");
        assert!(ModelRef::parse("claude-opus-5-5").is_err());
        assert!(ModelRef::parse("anthropic/").is_err());
    }

    #[test]
    fn unknown_provider_fails_instead_of_switching() {
        let e = ModelRef::parse("nowhere/x")
            .unwrap()
            .connect()
            .err()
            .unwrap();
        assert!(matches!(e, BrainError::Unavailable(_)));
    }

    #[test]
    fn ask_goes_through_guard_and_records_usage() {
        let mut p = mock_proxy();
        let mut sink = Recorded::default();
        let draft =
            "대규모 언어 모델은 긴 문맥에서 앞부분의 정보를 잘 활용하지 못하는 경향이 있다.";
        let req = AskRequest {
            question: "어때?".into(),
            context: vec![crate::ContextPart {
                tag: "near".into(),
                body: draft.into(),
            }],
            draft: draft.into(),
            ..Default::default()
        };
        let r = p.ask(&req, &mut sink).unwrap();
        assert_eq!(r.answer.verdict.blocked.len(), 1);
        assert_eq!(sink.0.len(), 1);
        assert_eq!(sink.0[0].0, "mock");
        assert_eq!(sink.0[0].2.input, 10);
    }

    /// 실패한 부름도 쓴 만큼 남는다. 부르기 전에 실패하면 남길 것이 없고, 앞 부름의 것을 다시 세지 않는다
    #[test]
    fn failed_calls_are_recorded_once() {
        use crate::engine::{Backend, Call, Raw};
        struct Bad(Vec<(&'static str, u64)>, Usage);
        impl Backend for Bad {
            fn name(&self) -> &str {
                "bad"
            }
            fn model(&self) -> &str {
                "m"
            }
            fn run(&mut self, _: &Call) -> Result<Raw, BrainError> {
                let (text, input) = self.0.remove(0);
                if input == 0 {
                    // 진짜 연결처럼 앞 부름의 양을 그대로 둔 채 실패한다
                    return Err(BrainError::Unavailable("연결 실패".into()));
                }
                self.1.input = input;
                Ok(Raw {
                    text: text.into(),
                    usage: self.1,
                    ..Default::default()
                })
            }
            fn spent(&mut self) -> Usage {
                std::mem::take(&mut self.1)
            }
        }
        let good = r#"{"items":[]}"#;
        let answers = vec![("형식 밖", 7), (good, 5), ("", 0)];
        let chat = Box::new(Engine(Bad(answers, Usage::default())));
        let mock = || ModelRef::parse("mock/echo").unwrap().connect().unwrap();
        let mut p = Proxy::with_brains(chat, mock(), mock());
        let mut sink = Recorded::default();
        assert!(p.ask(&AskRequest::default(), &mut sink).is_err());
        assert!(p.ask(&AskRequest::default(), &mut sink).is_ok());
        assert!(p.ask(&AskRequest::default(), &mut sink).is_err());
        let inputs: Vec<u64> = sink.0.iter().map(|r| r.2.input).collect();
        assert_eq!(inputs, [7, 5]);
        assert_eq!((sink.0[0].0.as_str(), sink.0[0].1.as_str()), ("bad", "m"));
    }

    #[test]
    fn sink_failure_does_not_drop_answer() {
        struct Broken;
        impl UsageSink for Broken {
            fn record(&mut self, _: &str, _: &str, _: &Usage) -> Result<(), String> {
                Err("디스크 가득".into())
            }
        }
        let mut p = mock_proxy();
        assert!(p.ask(&AskRequest::default(), &mut Broken).is_ok());
    }
}
