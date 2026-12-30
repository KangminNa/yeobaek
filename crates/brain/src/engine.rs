//! 여러 회사 공통 엔진. 회사마다 다른 것은 "지시문 + 사용자 메시지 (+ 스키마) (+ 웹 검색) → 글, 본 주소, 사용량"
//! 한 함수([`Backend::run`])뿐이다. 묻기·수집·써줘·검토·블록은 여기서 [`wire`]의 지시문과 읽기로 한다.
//! 그래서 차단 함수, 출처 확인, 근거 확인은 어느 회사를 붙여도 그대로 지난다(그것은 [`crate::ask`] 등 밖에서 한다).
//!
//! 검색과 구조화 출력은 함께 쓰지 않는다. 회사마다 검색 결과의 인용과 스키마를 함께 쓰면 답이 잘리거나 출처가 비는 문제가
//! 있어서, 검색할 때는 Anthropic 연결과 같이 JSON만 내라고 지시하고 받은 글을 엄격하게 읽는다.
//! 학술 검색 도구(`search_papers`)는 Anthropic API 연결에만 있다. Claude Code는 자료원의 검색 주소를 웹 도구로 연다
//! ([`crate::by_web`]). OpenAI·Google은 웹 검색으로 찾은 논문 주소를 같은 확인에 넘긴다.
//! 그 밖의 AI는 앱이 대신 찾아 준다([`crate::lookup`]).

use serde_json::Value;

use crate::block::{BlockMade, BlockRequest};
use crate::{
    AskRequest, Brain, BrainError, CollectPacket, Collected, Made, MakeRequest, Reply,
    ReviewRequest, Reviewed, Usage, wire,
};

/// 회사에 보낼 호출 하나
#[derive(Debug, Clone)]
pub struct Call {
    pub system: String,
    pub user: String,
    /// 기대하는 답 모양(스키마와 그 이름). 없으면 그냥 글.
    /// 검색할 때 이것을 회사에 구조화 출력으로 보낼지는 회사 연결이 정한다([`Call::wire_schema`])
    pub schema: Option<(&'static str, Value)>,
    /// 웹 검색을 켠다
    pub search: bool,
}

impl Call {
    /// 회사 API에 구조화 출력으로 보낼 스키마. 검색과 함께 쓰면 답이 잘리거나 출처가 비는 회사가 있어,
    /// 검색할 때는 보내지 않고 지시문대로 낸 JSON을 엄격하게 읽는다
    pub fn wire_schema(&self) -> Option<&(&'static str, Value)> {
        if self.search {
            None
        } else {
            self.schema.as_ref()
        }
    }
}

/// 회사가 돌려준 것
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Raw {
    pub text: String,
    /// 이번 호출의 검색 결과에 나온 주소. 출처 확인이 이것과 대조한다
    pub seen: Vec<String>,
    /// 앱이 대신 찾은 논문과 기록([`crate::lookup`]). 출처 확인이 다시 묻지 않고 쓴다
    pub papers: Vec<crate::scholar::Paper>,
    pub entries: Vec<crate::reference::Entry>,
    pub usage: Usage,
}

pub trait Backend: Send {
    fn name(&self) -> &str;
    fn model(&self) -> &str;
    fn run(&mut self, call: &Call) -> Result<Raw, BrainError>;
    /// 쓰는 대로 지금까지의 글을 통째로 알리며 받는다(스키마와 검색 없는 부름만).
    /// 흘려 받지 않는 회사는 다 쓴 뒤 한 번 알린다
    fn stream(&mut self, call: &Call, on_text: &mut dyn FnMut(&str)) -> Result<Raw, BrainError> {
        let raw = self.run(call)?;
        on_text(&raw.text);
        Ok(raw)
    }
    /// 지난 부름에 든 양을 꺼낸다(실패했어도). 꺼내면 비운다. 답을 버려도 쓴 양은 세려고 둔다
    fn spent(&mut self) -> Usage {
        Usage::default()
    }
    /// 그림 하나(이미지 모델만)
    fn paint(&mut self, _prompt: &str) -> Result<crate::block::Painted, BrainError> {
        Err(crate::not_a_painter())
    }
}

/// 회사 연결 하나를 두뇌로
pub struct Engine<B>(pub B);

impl<B: Backend> Engine<B> {
    fn structured(
        &mut self,
        system: &str,
        user: String,
        name: &'static str,
        schema: Value,
    ) -> Result<Raw, BrainError> {
        self.0.run(&Call {
            system: system.into(),
            user,
            schema: Some((name, schema)),
            search: false,
        })
    }
}

impl<B: Backend> Brain for Engine<B> {
    fn name(&self) -> &str {
        self.0.name()
    }

    fn model(&self) -> &str {
        self.0.model()
    }

    fn spent(&mut self) -> Usage {
        self.0.spent()
    }

    fn collect(&mut self, packet: &CollectPacket) -> Result<Collected, BrainError> {
        let raw = self.0.run(&Call {
            system: wire::COLLECT_SYSTEM.into(),
            user: wire::collect_message(packet),
            schema: Some(("cards", wire::cards_schema())),
            search: true,
        })?;
        let (cards, next) = wire::parse_cards(&raw.text)?;
        Ok(Collected {
            cards,
            next,
            seen: raw.seen,
            papers: raw.papers,
            entries: raw.entries,
            usage: raw.usage,
        })
    }

    fn ask(&mut self, req: &AskRequest) -> Result<Reply, BrainError> {
        let raw = self.structured(
            wire::SYSTEM,
            wire::ask_message(req),
            "items",
            wire::schema(),
        )?;
        Ok(Reply {
            items: wire::parse_items(&raw.text)?,
            usage: raw.usage,
        })
    }

    fn make(&mut self, req: &MakeRequest) -> Result<Made, BrainError> {
        if !req.research {
            let raw = self.0.run(&Call {
                system: wire::MAKE_SYSTEM.into(),
                user: wire::make_message(req),
                schema: None,
                search: false,
            })?;
            return Ok(Made {
                text: raw.text.trim().to_string(),
                usage: raw.usage,
                ..Default::default()
            });
        }
        let raw = self.0.run(&Call {
            system: format!("{}{}", wire::MAKE_SYSTEM, wire::MAKE_RESEARCH),
            user: wire::make_message(req),
            schema: Some(("made", wire::made_schema())),
            search: true,
        })?;
        let (text, sources) = wire::parse_made(&raw.text)?;
        Ok(Made {
            text,
            sources,
            seen: raw.seen,
            papers: raw.papers,
            entries: raw.entries,
            usage: raw.usage,
            ..Default::default()
        })
    }

    fn review(&mut self, req: &ReviewRequest) -> Result<Reviewed, BrainError> {
        let raw = self.structured(
            wire::REVIEW_SYSTEM,
            wire::review_message(req),
            "review",
            wire::review_schema(),
        )?;
        Ok(Reviewed {
            critiques: wire::parse_review(&raw.text)?,
            usage: raw.usage,
        })
    }

    fn read(
        &mut self,
        req: &crate::reading::ReadRequest,
    ) -> Result<crate::reading::ReadMade, BrainError> {
        let raw = self.structured(
            crate::reading::READ_SYSTEM,
            crate::reading::read_message(req),
            "reading",
            crate::reading::read_schema(),
        )?;
        Ok(crate::reading::ReadMade {
            draft: crate::reading::parse_read(&raw.text)?,
            usage: raw.usage,
        })
    }

    fn suggest(
        &mut self,
        req: &crate::suggest::SuggestRequest,
    ) -> Result<crate::suggest::SuggestMade, BrainError> {
        let raw = self.structured(
            crate::suggest::SUGGEST_SYSTEM,
            crate::suggest::suggest_message(req),
            "suggest",
            crate::suggest::suggest_schema(),
        )?;
        Ok(crate::suggest::SuggestMade {
            draft: crate::suggest::parse_suggest(&raw.text)?,
            usage: raw.usage,
        })
    }

    fn beside(
        &mut self,
        req: &crate::beside::BesideRequest,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<(String, Usage), BrainError> {
        let call = Call {
            system: crate::beside::BESIDE_SYSTEM.into(),
            user: crate::beside::beside_message(req),
            schema: None,
            search: false,
        };
        let raw = self.0.stream(&call, on_text)?;
        Ok((raw.text, raw.usage))
    }

    fn manage(
        &mut self,
        req: &crate::manage::ManageRequest,
    ) -> Result<crate::manage::ManageMade, BrainError> {
        let raw = self.structured(
            crate::manage::MANAGE_SYSTEM,
            crate::manage::manage_message(req),
            "manage",
            crate::manage::manage_schema(),
        )?;
        Ok(crate::manage::ManageMade {
            draft: crate::manage::parse_manage(&raw.text)?,
            usage: raw.usage,
        })
    }

    fn paint(&mut self, prompt: &str) -> Result<crate::block::Painted, BrainError> {
        self.0.paint(prompt)
    }

    fn block(&mut self, req: &BlockRequest) -> Result<BlockMade, BrainError> {
        let raw = self.structured(
            crate::block::BLOCK_SYSTEM,
            crate::block::block_message(req),
            "block",
            crate::block::block_schema(),
        )?;
        Ok(BlockMade {
            draft: crate::block::parse_block(&raw.text)?,
            usage: raw.usage,
        })
    }
}

/// HTTP 오류를 두뇌 오류로. 회사가 보낸 오류 글은 옮기지 않는다(키 일부를 되풀이하는 회사가 있다).
/// 회사가 붙인 오류 종류 이름만 남긴다
/// 회사 답의 몸통 상한. 그림(base64, 20MB까지)이 들어갈 만큼
pub(crate) const MAX_RESPONSE_BYTES: u64 = 40 * 1024 * 1024;

/// 답 몸통을 JSON으로(상한까지만 읽는다). 못 읽으면 Null
pub(crate) fn body_json(r: reqwest::blocking::Response) -> Result<serde_json::Value, BrainError> {
    use std::io::Read;
    let mut buf = Vec::new();
    r.take(MAX_RESPONSE_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|_| BrainError::Unavailable("답을 끝까지 받지 못했습니다".into()))?;
    if buf.len() as u64 > MAX_RESPONSE_BYTES {
        return Err(BrainError::Unavailable("답이 너무 큽니다".into()));
    }
    Ok(serde_json::from_slice(&buf).unwrap_or(serde_json::Value::Null))
}

/// 403: 키는 맞을 수 있다(API를 켜지 않음, 지역, 모델 권한). 키가 틀렸다고 하지 않는다
pub(crate) fn forbidden(kind: Option<&str>) -> BrainError {
    let kind: String = kind
        .unwrap_or("")
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '.')
        .take(60)
        .collect();
    BrainError::Unavailable(format!(
        "권한이 없습니다(403{}). 키는 맞을 수 있습니다: 그 회사 콘솔에서 API 사용 설정, 지역, 모델 권한을 봐 주세요",
        if kind.is_empty() {
            String::new()
        } else {
            format!(" {kind}")
        }
    ))
}

pub(crate) fn http_error(status: u16, kind: Option<&str>) -> BrainError {
    match status {
        401 => BrainError::Unauthorized,
        403 => forbidden(kind),
        429 => BrainError::RateLimited,
        _ => {
            let kind: String = kind
                .unwrap_or("")
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '.')
                .take(60)
                .collect();
            if kind.is_empty() {
                BrainError::Unavailable(format!("API 오류 ({status})"))
            } else {
                BrainError::Unavailable(format!("API 오류 {kind} ({status})"))
            }
        }
    }
}

/// 구조화 출력의 엄격 모드(OpenAI `strict`)는 모든 칸을 `required`에 두고 `additionalProperties: false`여야 한다
#[cfg(test)]
pub(crate) fn assert_strict(schema: &Value, at: &str) {
    if let Some(props) = schema.get("properties").and_then(Value::as_object) {
        let required: Vec<&str> = schema["required"]
            .as_array()
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        for k in props.keys() {
            assert!(required.contains(&k.as_str()), "{at}.{k}가 required에 없다");
        }
        assert_eq!(schema["additionalProperties"], false, "{at}");
        for (k, v) in props {
            assert_strict(v, &format!("{at}.{k}"));
        }
    }
    if let Some(items) = schema.get("items") {
        assert_strict(items, &format!("{at}[]"));
    }
    if let Some(any) = schema.get("anyOf").and_then(Value::as_array) {
        for (i, s) in any.iter().enumerate() {
            assert_strict(s, &format!("{at}|{i}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 받은 호출을 남기고 정해 둔 글을 돌려준다
    struct Canned {
        calls: Vec<Call>,
        text: String,
    }

    impl Backend for Canned {
        fn name(&self) -> &str {
            "canned"
        }
        fn model(&self) -> &str {
            "m"
        }
        fn run(&mut self, call: &Call) -> Result<Raw, BrainError> {
            self.calls.push(call.clone());
            Ok(Raw {
                text: self.text.clone(),
                seen: vec!["https://example.org/a".into()],
                usage: Usage {
                    input: 1,
                    ..Default::default()
                },
                ..Default::default()
            })
        }
    }

    fn engine(text: &str) -> Engine<Canned> {
        Engine(Canned {
            calls: vec![],
            text: text.into(),
        })
    }

    #[test]
    fn schemas_are_strict() {
        assert_strict(&wire::schema(), "items");
        assert_strict(&wire::review_schema(), "review");
        assert_strict(&crate::reading::read_schema(), "reading");
        assert_strict(&crate::block::block_schema(), "block");
        assert_strict(&crate::suggest::suggest_schema(), "suggest");
        assert_strict(&crate::manage::manage_schema(), "manage");
        assert_strict(&wire::cards_schema(), "cards");
        assert_strict(&wire::made_schema(), "made");
    }

    #[test]
    fn each_job_uses_the_shared_prompts_and_readers() {
        let mut e = engine(r#"{"items":[{"kind":"info","text":"정보"}]}"#);
        let r = e.ask(&AskRequest::default()).unwrap();
        assert_eq!(r.items.len(), 1);
        let c = &e.0.calls[0];
        assert_eq!(c.system, wire::SYSTEM);
        assert_eq!(c.schema.as_ref().unwrap().0, "items");
        assert!(!c.search);

        let mut e = engine(r#"{"cards":[]}"#);
        let got = e.collect(&CollectPacket::default()).unwrap();
        assert_eq!(got.seen, ["https://example.org/a"]);
        let c = &e.0.calls[0];
        assert!(c.search && c.schema.as_ref().unwrap().0 == "cards");
        assert!(
            c.wire_schema().is_none(),
            "검색할 때는 API에 스키마를 보내지 않는다"
        );

        let mut e = engine("  넣을 글  ");
        let made = e.make(&MakeRequest::default()).unwrap();
        assert_eq!(made.text, "넣을 글");
        assert!(!e.0.calls[0].search);

        let mut e = engine(r#"{"text":"글[1]","sources":[]}"#);
        let made = e
            .make(&MakeRequest {
                research: true,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(made.seen, ["https://example.org/a"]);
        assert!(e.0.calls[0].system.contains("찾아 쓰기"));
        assert_eq!(e.0.calls[0].schema.as_ref().unwrap().0, "made");

        // 형식 밖이면 버린다
        let mut e = engine("그냥 글");
        assert!(matches!(
            e.ask(&AskRequest::default()),
            Err(BrainError::Malformed(_))
        ));
    }

    #[test]
    fn http_errors_keep_only_the_kind() {
        assert_eq!(http_error(401, None), BrainError::Unauthorized);
        assert_eq!(http_error(429, Some("x")), BrainError::RateLimited);
        // 403은 틀린 키가 아니다
        let e = http_error(403, Some("PERMISSION_DENIED")).to_string();
        assert!(
            e.contains("권한이 없습니다") && e.contains("PERMISSION_DENIED"),
            "{e}"
        );
        let e = http_error(400, Some("invalid_request_error: sk-abc***")).to_string();
        assert!(!e.contains("sk") && !e.contains("abc"), "{e}");
        assert!(e.contains("invalid_request_error"), "{e}");
        assert!(e.contains("(400)"));
    }
}
