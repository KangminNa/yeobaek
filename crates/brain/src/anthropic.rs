//! Anthropic 연결. 공식 SDK(`anthropic` 크레이트)로 Messages API를 부른다.
//!
//! - 키: SDK가 찾는 순서 그대로(`ANTHROPIC_API_KEY`, `ant auth login` 프로필 등). 여백은 키를 읽거나 저장하지 않는다.
//!   OS 키체인은 9단계(첫 실행)에서 붙인다.
//! - 형식: 구조화 출력(`output_config.format`)으로 [`wire::schema`]를 강제하고, 받은 글은 [`wire::parse_items`]로 다시 확인한다.
//! - 거절 시 다른 모델로 넘기는 서버 기능(`fallbacks`)은 켜지 않는다. 원칙 "몰래 두뇌를 바꾸지 않는다" 때문이다.
//!
//! SDK는 비동기다. 지금 `Brain` 트레이트는 동기라서 안에 작은 tokio 런타임을 두고 `block_on`으로 부른다.
//! 그래서 이미 tokio 런타임 안(Tauri 명령 등)에서는 `spawn_blocking`으로 감싸서 불러야 한다.

use anthropic::types::messages::{
    EffortLevel, JsonOutputFormat, Message, MessageCreateParams, MessageParam, OutputConfig,
    StopReason,
};
use anthropic::{ApiErrorKind, CallError, Client};

use crate::{AskRequest, Brain, BrainError, CollectPacket, Reply, Usage, wire};

/// 패널 답은 짧다. 생각(adaptive thinking)도 이 안에 들어가므로 넉넉히 둔다
const MAX_TOKENS: i64 = 16_000;

pub struct AnthropicBrain {
    client: Client,
    model: String,
    effort: EffortLevel,
    rt: tokio::runtime::Runtime,
}

impl AnthropicBrain {
    /// 키는 SDK가 환경에서 찾는다
    pub fn from_env(model: impl Into<String>) -> Result<Self, BrainError> {
        let client = Client::from_env().map_err(|e| BrainError::Unavailable(e.to_string()))?;
        Self::with_client(client, model)
    }

    /// 만든 클라이언트를 쓴다. 시험에서 가짜 서버를 가리킬 때
    pub fn with_client(client: Client, model: impl Into<String>) -> Result<Self, BrainError> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| BrainError::Unavailable(e.to_string()))?;
        Ok(Self {
            client,
            model: model.into(),
            effort: EffortLevel::Medium,
            rt,
        })
    }

    fn call(&mut self, user: String) -> Result<Reply, BrainError> {
        let params =
            MessageCreateParams::new(self.model.clone(), [MessageParam::user(user)], MAX_TOKENS)
                .system(wire::SYSTEM)
                .output_config(
                    OutputConfig::new()
                        .effort(self.effort.clone())
                        .format(JsonOutputFormat::new(wire::schema())),
                );
        let message = self
            .rt
            .block_on(async { self.client.messages().create(&params).await })
            .map_err(map_error)?;
        read(&message)
    }
}

impl Brain for AnthropicBrain {
    fn name(&self) -> &str {
        "anthropic"
    }

    fn model(&self) -> &str {
        &self.model
    }

    fn collect(&mut self, packet: &CollectPacket) -> Result<Reply, BrainError> {
        // 웹 검색 서버 도구는 6단계(차면 보내기)에서 붙인다
        self.call(wire::collect_message(packet))
    }

    fn ask(&mut self, req: &AskRequest) -> Result<Reply, BrainError> {
        self.call(wire::ask_message(req))
    }
}

fn read(message: &Message) -> Result<Reply, BrainError> {
    match message.stop_reason {
        Some(StopReason::Refusal) => return Err(BrainError::Refused),
        Some(StopReason::MaxTokens) => {
            return Err(BrainError::Malformed(
                "답이 길이 한도에서 잘렸습니다".into(),
            ));
        }
        _ => {}
    }
    let items = wire::parse_items(&message.text())?;
    Ok(Reply {
        items,
        usage: usage(message),
    })
}

fn usage(message: &Message) -> Usage {
    let u = &message.usage;
    let n = |v: i64| u64::try_from(v).unwrap_or(0);
    Usage {
        input: n(u.input_tokens),
        output: n(u.output_tokens),
        cache_read: u.cache_read_input_tokens.map(n).unwrap_or(0),
        searches: u
            .server_tool_use
            .as_ref()
            .map(|s| n(s.web_search_requests))
            .unwrap_or(0),
    }
}

/// SDK 오류를 두뇌 오류로. 메시지에 키가 섞여 나가지 않도록 SDK 오류 글은 종류만 남긴다
fn map_error(e: CallError) -> BrainError {
    match e {
        CallError::Api(api) => match api.kind() {
            ApiErrorKind::Authentication | ApiErrorKind::PermissionDenied => {
                BrainError::Unauthorized
            }
            ApiErrorKind::RateLimit => BrainError::RateLimited,
            kind => BrainError::Unavailable(format!("API 오류 {kind:?} ({})", api.status())),
        },
        CallError::Timeout(_) => BrainError::Unavailable("시간 초과".into()),
        CallError::Connection(_) => BrainError::Unavailable("연결 실패".into()),
        other => BrainError::Unavailable(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    //! 가짜 서버에 녹화한 응답을 돌려받아, 요청 모양과 답 읽기를 네트워크 없이 시험한다

    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::thread;

    use serde_json::{Value, json};
    use yeobaek_core::guard::ItemKind;

    use super::*;

    /// 요청 하나를 받아 `status`와 `body`로 답하고, 받은 요청 본문을 돌려준다
    fn serve_once(status: u16, body: Value) -> (String, thread::JoinHandle<Value>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let handle = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream);
            let mut len = 0usize;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" {
                    break;
                }
                let lower = line.to_ascii_lowercase();
                if let Some(v) = lower.strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap();
                }
            }
            let mut req = vec![0; len];
            reader.read_exact(&mut req).unwrap();
            let body = body.to_string();
            let resp = format!(
                "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            reader.get_mut().write_all(resp.as_bytes()).unwrap();
            serde_json::from_slice(&req).unwrap()
        });
        (url, handle)
    }

    fn brain(url: &str) -> AnthropicBrain {
        let client = Client::builder()
            .api_key("test-key")
            .base_url(url)
            .max_retries(0)
            .build()
            .unwrap();
        AnthropicBrain::with_client(client, "claude-opus-5-5").unwrap()
    }

    fn message(text: &str, stop: &str) -> Value {
        json!({
            "id": "msg_test",
            "type": "message",
            "role": "assistant",
            "model": "claude-opus-5-5",
            "content": [{ "type": "text", "text": text }],
            "stop_reason": stop,
            "stop_sequence": null,
            "usage": {
                "input_tokens": 1200,
                "output_tokens": 80,
                "cache_read_input_tokens": 1000,
                "server_tool_use": { "web_search_requests": 0, "web_fetch_requests": 0 }
            }
        })
    }

    #[test]
    fn sends_schema_and_reads_items_and_usage() {
        let text =
            r#"{"items":[{"kind":"counter","text":"학습 데이터 길이 분포로도 설명됩니다."}]}"#;
        let (url, server) = serve_once(200, message(text, "end_turn"));
        let req = AskRequest {
            question: "반론이 있을까?".into(),
            purpose: "누가 읽나: 심사위원".into(),
            ..Default::default()
        };
        let reply = brain(&url).ask(&req).unwrap();
        let sent = server.join().unwrap();

        assert_eq!(reply.items[0].kind, ItemKind::Counter);
        assert_eq!(reply.usage.input, 1200);
        assert_eq!(reply.usage.cache_read, 1000);

        assert_eq!(sent["model"], "claude-opus-5-5");
        assert_eq!(sent["output_config"]["format"]["type"], "json_schema");
        assert_eq!(sent["output_config"]["effort"], "medium");
        assert!(sent.get("fallbacks").is_none(), "다른 모델로 넘기지 않는다");
        let user = sent["messages"][0]["content"].to_string();
        assert!(user.contains("<purpose>") && user.contains("<question>"));
    }

    #[test]
    fn prose_answer_is_dropped() {
        let (url, server) = serve_once(200, message("이렇게 고쳐 쓰면 됩니다: ...", "end_turn"));
        let e = brain(&url).ask(&AskRequest::default()).unwrap_err();
        server.join().unwrap();
        assert!(matches!(e, BrainError::Malformed(_)));
    }

    #[test]
    fn refusal_is_reported_not_rerouted() {
        let (url, server) = serve_once(200, message("", "refusal"));
        let e = brain(&url).ask(&AskRequest::default()).unwrap_err();
        server.join().unwrap();
        assert_eq!(e, BrainError::Refused);
    }

    #[test]
    fn status_401_means_reconnect() {
        let err = json!({
            "type": "error",
            "error": { "type": "authentication_error", "message": "invalid x-api-key" }
        });
        let (url, server) = serve_once(401, err);
        let e = brain(&url).ask(&AskRequest::default()).unwrap_err();
        server.join().unwrap();
        assert_eq!(e, BrainError::Unauthorized);
    }
}
