//! OpenAI 호환 API(`POST {주소}/chat/completions`). OpenRouter, Ollama, LM Studio, vLLM 등 많은 곳이 이 꼴을 받는다.
//!
//! - 답 모양은 `response_format`으로 부탁하고 지시문에도 적는다. 받지 않는 곳(400, 422 등)이면 지시문만으로 다시 부탁한다.
//! - 웹 검색은 곳마다 달라 쓰지 않는다. 찾는 일은 앱이 한다([`crate::lookup`]).
//! - 넘겨주기를 따르지 않는다(키와 글이 다른 곳으로 가지 않게).
//! - 회사의 오류 글은 옮기지 않는다.

use std::time::Duration;

use reqwest::Url;
use reqwest::blocking::Client;
use reqwest::redirect::Policy;
use serde_json::{Value, json};

use crate::engine::{Backend, Call, Raw, body_json, http_error};
use crate::keys::Secret;
use crate::links::is_near;
use crate::{BrainError, Usage};

/// 내 컴퓨터에서 도는 모델은 느리다
const TIMEOUT: Duration = Duration::from_secs(300);
const LIST_TIMEOUT: Duration = Duration::from_secs(15);

pub struct Compat {
    http: Client,
    base: String,
    near: bool,
    key: Option<Secret>,
    name: String,
    model: String,
    /// `response_format`을 받지 않는 곳으로 드러났다
    plain: bool,
    /// 지난 부름에 든 양([`Backend::spent`])
    spent: Usage,
}

impl Compat {
    pub fn new(
        name: &str,
        base: &str,
        key: Option<Secret>,
        model: &str,
    ) -> Result<Self, BrainError> {
        // 손으로 고친 설정 파일의 주소도 같은 규칙으로 본다
        let base = crate::links::base_url(base).map_err(BrainError::Blocked)?;
        let near = Url::parse(&base).is_ok_and(|u| is_near(&u));
        let b = Client::builder()
            .timeout(TIMEOUT)
            .user_agent(concat!("yeobaek/", env!("CARGO_PKG_VERSION")))
            .redirect(Policy::none());
        // 이 컴퓨터의 모델은 프록시로 찾지 않는다
        let b = if near { b.no_proxy() } else { b };
        Ok(Self {
            http: b
                .build()
                .map_err(|_| BrainError::Unavailable("HTTP 연결을 만들지 못했습니다".into()))?,
            base,
            near,
            key,
            name: name.into(),
            model: model.into(),
            plain: false,
            spent: Usage::default(),
        })
    }

    fn send(&self, r: reqwest::blocking::RequestBuilder) -> Result<(u16, Value), BrainError> {
        let r = match &self.key {
            Some(k) => r.bearer_auth(k.expose()),
            None => r,
        };
        let r = r.send().map_err(|e| {
            BrainError::Unavailable(if e.is_timeout() {
                "시간 초과".into()
            } else if self.near {
                format!(
                    "\u{201c}{}\u{201d}에 연결하지 못했습니다. 그 프로그램이 켜져 있는지 봐 주세요",
                    self.name
                )
            } else {
                "연결 실패".into()
            })
        })?;
        Ok((r.status().as_u16(), body_json(r)?))
    }

    fn body(&self, call: &Call, format: bool) -> Value {
        let mut system = call.system.clone();
        if let Some((_, schema)) = &call.schema {
            system.push_str(&crate::tools::shape_note(schema));
        }
        let mut body = json!({
            "model": self.model,
            "messages": [
                { "role": "system", "content": system },
                { "role": "user", "content": call.user },
            ],
            "stream": false,
        });
        if format && let Some((name, schema)) = &call.schema {
            body["response_format"] = json!({ "type": "json_schema", "json_schema": {
                "name": name, "schema": schema, "strict": true,
            }});
        }
        body
    }

    fn post(&self, body: &Value) -> Result<(u16, Value), BrainError> {
        self.send(
            self.http
                .post(format!("{}/chat/completions", self.base))
                .header("content-type", "application/json")
                .body(body.to_string()),
        )
    }

    /// 글을 쓸 수 있는 모델 이름. 목록을 주지 않는 곳이면 `Err`
    pub fn models(&self) -> Result<Vec<String>, BrainError> {
        let (status, v) = self.send(
            self.http
                .get(format!("{}/models", self.base))
                .timeout(LIST_TIMEOUT),
        )?;
        if !(200..300).contains(&status) {
            return Err(failed(status, &v));
        }
        let list = v["data"]
            .as_array()
            .or(v.as_array())
            .ok_or_else(|| BrainError::Unavailable("이 주소는 모델 목록을 주지 않습니다".into()))?;
        let mut names: Vec<String> = list
            .iter()
            .filter_map(|m| m["id"].as_str())
            .filter(|id| writes(id))
            .map(String::from)
            .collect();
        names.sort();
        names.dedup();
        Ok(names)
    }
}

/// 목록에서 글 모델이 아닌 것을 뺀다(임베딩, 소리, 그림)
fn writes(id: &str) -> bool {
    let id = id.to_lowercase();
    let other = [
        "embed",
        "whisper",
        "tts",
        "dall-e",
        "gpt-image",
        "rerank",
        "moderation",
        "transcribe",
    ];
    !id.is_empty() && !other.iter().any(|o| id.contains(o))
}

fn failed(status: u16, v: &Value) -> BrainError {
    match status {
        402 => BrainError::Blocked(
            "그 AI 계정의 잔액이 모자랍니다. 그 회사의 페이지에서 확인해 주세요".into(),
        ),
        404 => BrainError::Unavailable(
            "주소나 모델을 찾지 못했습니다(404). 주소와 고른 모델을 봐 주세요".into(),
        ),
        300..400 => BrainError::Unavailable(
            "다른 주소로 넘기려 해서 멈췄습니다. 주소를 끝까지 정확히 적어 주세요".into(),
        ),
        _ => http_error(
            status,
            v["error"]["code"].as_str().or(v["error"]["type"].as_str()),
        ),
    }
}

/// 이 상태면 `response_format`을 몰라서일 수 있다
fn maybe_format(status: u16) -> bool {
    matches!(status, 400 | 404 | 415 | 422 | 500 | 501)
}

fn used(v: &Value) -> Option<Usage> {
    let u = &v["usage"];
    let n = |x: &Value| x.as_u64().unwrap_or(0);
    let (input, output) = (n(&u["prompt_tokens"]), n(&u["completion_tokens"]));
    (input + output > 0).then(|| Usage {
        input,
        output,
        cache_read: n(&u["prompt_tokens_details"]["cached_tokens"]),
        ..Default::default()
    })
}

impl Backend for Compat {
    fn name(&self) -> &str {
        &self.name
    }

    fn model(&self) -> &str {
        &self.model
    }

    fn run(&mut self, call: &Call) -> Result<Raw, BrainError> {
        self.spent = Usage::default();
        let format = call.schema.is_some() && !self.plain;
        let (mut status, mut v) = self.post(&self.body(call, format))?;
        if format && maybe_format(status) {
            (status, v) = self.post(&self.body(call, false))?;
            // 빼니 된다: 다음부터는 처음부터 뺀다
            self.plain = (200..300).contains(&status);
        }
        if !(200..300).contains(&status) {
            return Err(failed(status, &v));
        }
        // 200으로 오류를 돌려주는 곳이 있다
        let c = &v["choices"][0];
        if c.is_null() {
            let code = v["error"]["code"].as_u64().map(|c| c as u16);
            return Err(match code {
                Some(code) => failed(code, &v),
                None => BrainError::Unavailable("답을 읽지 못했습니다. 주소를 봐 주세요".into()),
            });
        }
        let text = c["message"]["content"].as_str().unwrap_or("");
        let sent = format!("{}{}", call.system, call.user);
        let usage = used(&v).unwrap_or_else(|| crate::tools::guess(&sent, text));
        self.spent = usage;
        if c["message"]["refusal"].is_string() || c["finish_reason"] == "content_filter" {
            return Err(BrainError::Refused);
        }
        if c["finish_reason"] == "length" {
            return Err(BrainError::Malformed(
                "답이 길이 한도에서 잘렸습니다".into(),
            ));
        }
        Ok(Raw {
            text: crate::tools::answer(text, call.schema.is_some()),
            usage,
            ..Default::default()
        })
    }

    fn spent(&mut self) -> Usage {
        std::mem::take(&mut self.spent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_http::serve;

    fn call(schema: bool) -> Call {
        Call {
            system: "지시".into(),
            user: "부탁".into(),
            schema: schema.then(|| ("t", json!({"type": "object", "properties": {"a": {"type": "integer"}}, "required": ["a"], "additionalProperties": false}))),
            search: false,
        }
    }

    fn ok(content: &str) -> (u16, String, String) {
        let v = json!({"choices": [{"message": {"content": content}, "finish_reason": "stop"}],
            "usage": {"prompt_tokens": 20, "completion_tokens": 3}});
        (200, String::new(), v.to_string())
    }

    #[test]
    fn it_sends_the_schema_and_reads_the_answer() {
        let (url, h) = serve(vec![ok("<think>음 {a}</think>\n```json\n{\"a\": 1}\n```")]);
        let mut c = Compat::new(
            "집",
            &format!("{url}/v1"),
            Some(Secret::new("k-123")),
            "qwen",
        )
        .unwrap();
        let raw = c.run(&call(true)).unwrap();
        assert_eq!(raw.text, "{\"a\":1}");
        assert_eq!((raw.usage.input, raw.usage.output), (20, 3));
        let got = &h.join().unwrap()[0];
        assert_eq!(got.line, "POST /v1/chat/completions");
        assert_eq!(got.header("authorization"), Some("Bearer k-123"));
        assert_eq!(got.body["model"], "qwen");
        assert_eq!(got.body["response_format"]["json_schema"]["name"], "t");
        assert_eq!(got.body["messages"][1]["content"], "부탁");
        assert!(
            got.body["messages"][0]["content"]
                .as_str()
                .unwrap()
                .contains("JSON 스키마")
        );
    }

    /// 답 모양을 받지 않는 곳: 빼고 다시 부탁하고, 다음부터는 처음부터 뺀다
    #[test]
    fn it_asks_again_without_the_format_and_remembers() {
        let no = (
            400,
            String::new(),
            json!({"error": {"message": "response_format k-secret"}}).to_string(),
        );
        let (url, h) = serve(vec![no, ok("{\"a\":1}"), ok("{\"a\":2}")]);
        let mut c = Compat::new("집", &url, None, "m").unwrap();
        c.run(&call(true)).unwrap();
        c.run(&call(true)).unwrap();
        let got = h.join().unwrap();
        assert!(!got[0].body["response_format"].is_null());
        assert!(
            got[1].body["response_format"].is_null() && got[2].body["response_format"].is_null()
        );
        assert_eq!(got[0].header("authorization"), None);
    }

    #[test]
    fn failures_are_named_without_the_company_text() {
        let e = |status: u16, v: Value| {
            let (url, h) = serve(vec![(status, String::new(), v.to_string())]);
            let e = Compat::new("집", &url, None, "m")
                .unwrap()
                .run(&call(false))
                .unwrap_err();
            h.join().unwrap();
            assert!(!e.to_string().contains("SECRET"), "{e}");
            e
        };
        let secret = json!({"error": {"message": "SECRET", "code": "bad key SECRET"}});
        assert_eq!(e(401, secret.clone()), BrainError::Unauthorized);
        assert!(matches!(e(402, secret.clone()), BrainError::Blocked(_)));
        assert!(e(404, secret.clone()).to_string().contains("모델을 찾지"));
        assert!(e(302, secret).to_string().contains("다른 주소"));
        assert_eq!(
            e(200, json!({"error": {"code": 429, "message": "SECRET"}})),
            BrainError::RateLimited
        );
        let cut = json!({"choices": [{"message": {"content": "반"}, "finish_reason": "length"}]});
        assert!(matches!(e(200, cut), BrainError::Malformed(_)));
        // 꺼져 있는 내 컴퓨터의 모델
        let off = Compat::new("올라마", "http://127.0.0.1:1/v1", None, "m")
            .unwrap()
            .run(&call(false))
            .unwrap_err();
        assert!(off.to_string().contains("켜져 있는지"), "{off}");
    }

    #[test]
    fn lists_only_writing_models_and_counts_by_letters_when_usage_is_missing() {
        let list = json!({"data": [{"id": "qwen3:8b"}, {"id": "nomic-embed-text"}, {"id": "a/b"}]});
        let bare = json!({"choices": [{"message": {"content": "가나다라"}}]});
        let (url, h) = serve(vec![
            (200, String::new(), list.to_string()),
            (200, String::new(), bare.to_string()),
        ]);
        let mut c = Compat::new("집", &url, None, "m").unwrap();
        assert_eq!(c.models().unwrap(), ["a/b", "qwen3:8b"]);
        let raw = c.run(&call(false)).unwrap();
        assert_eq!((raw.usage.input, raw.usage.output), (4, 4));
        assert_eq!(h.join().unwrap()[0].line, "GET /models");
    }
}
