//! OpenAI 연결(Responses API). 키는 키체인에만 둔다: 직접 HTTP로 부르므로 환경 변수를 쓰려면 여백이 값을 읽어야 해서다.
//!
//! - 구조화 출력은 `text.format = json_schema, strict`로 보낸다.
//! - 웹 검색은 `web_search` 도구로 켜고, 이때는 스키마를 쓰지 않는다([`crate::engine`] 참고).
//! - 본 주소는 `web_search_call.action.sources`와 답의 `url_citation`에서 모은다.
//! - 오류 글은 옮기지 않고 종류만 남긴다([`crate::engine::http_error`]).

use std::time::Duration;

use reqwest::blocking::Client;
use serde_json::{Value, json};

use crate::engine::{Backend, Call, Raw, http_error};
use crate::keys::{KeyStore, Secret};
use crate::{BrainError, Usage};

pub const PROVIDER: &str = "openai";
const BASE: &str = "https://api.openai.com";
const MAX_OUTPUT: u64 = 16_000;
const TIMEOUT: Duration = Duration::from_secs(180);

pub struct OpenAi {
    http: Client,
    base: String,
    key: Secret,
    model: String,
    /// 지난 부름에 든 양([`Backend::spent`])
    spent: Usage,
}

pub(crate) fn http() -> Result<Client, BrainError> {
    Client::builder()
        .timeout(TIMEOUT)
        .build()
        .map_err(|_| BrainError::Unavailable("HTTP 연결을 만들지 못했습니다".into()))
}

/// 보낸 요청이 실패했을 때. reqwest 오류 글에는 주소가 들어가므로(키는 머리에 있어 들어가지 않는다) 종류만 남긴다
pub(crate) fn send_error(e: reqwest::Error) -> BrainError {
    if e.is_timeout() {
        BrainError::Unavailable("시간 초과".into())
    } else {
        BrainError::Unavailable("연결 실패".into())
    }
}

impl OpenAi {
    pub fn connect(model: impl Into<String>, keys: &dyn KeyStore) -> Result<Self, BrainError> {
        let key = match keys.get(PROVIDER) {
            Ok(Some(k)) => k,
            _ => {
                return Err(BrainError::Unavailable(
                    "OpenAI 키가 없습니다. 설정에서 넣어 주세요".into(),
                ));
            }
        };
        Self::with(BASE, key, model)
    }

    pub fn with(base: &str, key: Secret, model: impl Into<String>) -> Result<Self, BrainError> {
        Ok(Self {
            http: http()?,
            base: base.trim_end_matches('/').to_string(),
            key,
            model: model.into(),
            spent: Usage::default(),
        })
    }

    fn body(&self, call: &Call) -> Value {
        let mut body = json!({
            "model": self.model,
            "instructions": call.system,
            "input": call.user,
            "max_output_tokens": MAX_OUTPUT,
            "store": false,
        });
        if let Some((name, schema)) = call.wire_schema() {
            body["text"] = json!({"format": {
                "type": "json_schema", "name": name, "schema": schema, "strict": true,
            }});
        }
        if call.search {
            body["tools"] = json!([{"type": "web_search"}]);
            body["include"] = json!(["web_search_call.action.sources"]);
        }
        body
    }

    fn get(&self, path: &str) -> Result<Value, BrainError> {
        let r = self
            .http
            .get(format!("{}{path}", self.base))
            .bearer_auth(self.key.expose())
            .send()
            .map_err(send_error)?;
        read_json(r)
    }

    /// 키가 맞는지 본다(모델 목록 한 번)
    pub fn check(&self) -> Result<(), BrainError> {
        self.get("/v1/models").map(|_| ())
    }

    /// 글을 쓸 수 있는 모델 이름. 이름은 시점마다 바뀌므로 코드에 박지 않고 받는다
    pub fn models(&self) -> Result<Vec<String>, BrainError> {
        Ok(self.lists()?.0)
    }

    /// (글 모델, 그림 모델)
    pub fn lists(&self) -> Result<(Vec<String>, Vec<String>), BrainError> {
        let v = self.get("/v1/models")?;
        let ids: Vec<&str> = v["data"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| m["id"].as_str())
            .collect();
        let mut text: Vec<String> = ids
            .iter()
            .filter(|id| is_text_model(id))
            .map(|s| s.to_string())
            .collect();
        let mut image: Vec<String> = ids
            .iter()
            .filter(|id| is_image_model(id))
            .map(|s| s.to_string())
            .collect();
        text.sort();
        image.sort();
        Ok((text, image))
    }

    fn images_body(&self, prompt: &str) -> Value {
        let mut body = json!({ "model": self.model, "prompt": prompt, "n": 1 });
        // GPT 그림 모델은 늘 base64로 준다. 예전 모델(dall-e)은 주소가 기본이라 base64를 달라고 한다
        if self.model.starts_with("dall-e") {
            body["response_format"] = json!("b64_json");
        }
        body
    }
}

/// 목록에는 그림·소리·임베딩 모델도 있다. 글 모델만 남긴다
fn is_text_model(id: &str) -> bool {
    let text =
        id.starts_with("gpt-") || id.starts_with('o') && id[1..].starts_with(char::is_numeric);
    let other = [
        "audio",
        "realtime",
        "tts",
        "transcribe",
        "image",
        "embedding",
        "search",
        "instruct",
        "moderation",
    ];
    text && !other.iter().any(|o| id.contains(o))
}

/// 그림 모델(Images API)
fn is_image_model(id: &str) -> bool {
    id.starts_with("gpt-image") || id.starts_with("dall-e")
}

/// 답을 JSON으로. 실패 상태면 오류 종류만 남긴다
pub(crate) fn read_json(r: reqwest::blocking::Response) -> Result<Value, BrainError> {
    let status = r.status().as_u16();
    let v: Value = crate::engine::body_json(r)?;
    if !(200..300).contains(&status) {
        let kind = v["error"]["code"].as_str().or(v["error"]["type"].as_str());
        return Err(http_error(status, kind));
    }
    Ok(v)
}

/// 든 양. 답을 버리게 되어도 센다
fn used(v: &Value) -> Usage {
    let u = &v["usage"];
    let searches = v["output"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|i| i["type"] == "web_search_call")
        .count();
    Usage {
        input: u["input_tokens"].as_u64().unwrap_or(0),
        output: u["output_tokens"].as_u64().unwrap_or(0),
        cache_read: u["input_tokens_details"]["cached_tokens"]
            .as_u64()
            .unwrap_or(0),
        searches: searches as u64,
    }
}

/// Responses 답을 글, 본 주소, 사용량으로
fn parse(v: &Value) -> Result<Raw, BrainError> {
    let mut raw = Raw {
        usage: used(v),
        ..Default::default()
    };
    for item in v["output"].as_array().into_iter().flatten() {
        match item["type"].as_str() {
            Some("web_search_call") => {
                for s in item["action"]["sources"].as_array().into_iter().flatten() {
                    if let Some(u) = s["url"].as_str() {
                        raw.seen.push(u.to_string());
                    }
                }
            }
            Some("message") => {
                for c in item["content"].as_array().into_iter().flatten() {
                    match c["type"].as_str() {
                        Some("output_text") => {
                            raw.text.push_str(c["text"].as_str().unwrap_or(""));
                            for a in c["annotations"].as_array().into_iter().flatten() {
                                if a["type"] == "url_citation"
                                    && let Some(u) = a["url"].as_str()
                                {
                                    raw.seen.push(u.to_string());
                                }
                            }
                        }
                        Some("refusal") => return Err(BrainError::Refused),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    if v["status"] == "incomplete" {
        let why = v["incomplete_details"]["reason"].as_str().unwrap_or("");
        return Err(if why == "content_filter" {
            BrainError::Refused
        } else {
            BrainError::Malformed("답이 길이 한도에서 잘렸습니다".into())
        });
    }
    raw.seen.sort();
    raw.seen.dedup();
    Ok(raw)
}

impl Backend for OpenAi {
    fn name(&self) -> &str {
        PROVIDER
    }

    fn model(&self) -> &str {
        &self.model
    }

    fn run(&mut self, call: &Call) -> Result<Raw, BrainError> {
        let r = self
            .http
            .post(format!("{}/v1/responses", self.base))
            .bearer_auth(self.key.expose())
            .header("content-type", "application/json")
            .body(self.body(call).to_string())
            .send()
            .map_err(send_error)?;
        let v = read_json(r)?;
        self.spent = used(&v);
        parse(&v)
    }

    fn spent(&mut self) -> Usage {
        std::mem::take(&mut self.spent)
    }

    fn paint(&mut self, prompt: &str) -> Result<crate::block::Painted, BrainError> {
        use base64::Engine as _;
        let r = self
            .http
            .post(format!("{}/v1/images/generations", self.base))
            .bearer_auth(self.key.expose())
            .header("content-type", "application/json")
            .body(self.images_body(prompt).to_string())
            .send()
            .map_err(send_error)?;
        let v = match read_json(r) {
            // 안전 규칙에 걸린 요청은 400 moderation_blocked로 온다
            Err(BrainError::Unavailable(m))
                if m.contains("moderation") || m.contains("content_policy") =>
            {
                return Err(BrainError::Refused);
            }
            other => other?,
        };
        let b64 = v["data"][0]["b64_json"]
            .as_str()
            .ok_or_else(|| BrainError::Malformed("그림이 오지 않았습니다".into()))?;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(b64)
            .map_err(|_| BrainError::Malformed("그림을 읽지 못했습니다".into()))?;
        let u = &v["usage"];
        Ok(crate::block::Painted {
            picture: crate::block::Picture {
                bytes,
                mime: String::new(),
            },
            usage: crate::Usage {
                input: u["input_tokens"].as_u64().unwrap_or(0),
                output: u["output_tokens"].as_u64().unwrap_or(0),
                ..Default::default()
            },
        })
    }
}

/// 새 키로 한 번 확인한다. 저장하기 전에 부른다
pub fn check_key(key: &Secret) -> Result<(), BrainError> {
    OpenAi::with(BASE, key.clone(), "")?.check()
}

/// 키체인 키로 모델 목록을 받는다: (글 모델, 그림 모델)
pub fn list_models(keys: &dyn KeyStore) -> Result<(Vec<String>, Vec<String>), BrainError> {
    OpenAi::connect("", keys)?.lists()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::engine::Engine;
    use crate::fake_http::serve;
    use crate::{AskRequest, Brain};

    const KEY: &str = "sk-proj-test-abcdefghijklmnopqrstuvwxyz";

    fn brain(url: &str) -> Engine<OpenAi> {
        Engine(OpenAi::with(url, Secret::new(KEY), "gpt-test").unwrap())
    }

    fn reply(text: &str) -> String {
        json!({
            "status": "completed",
            "output": [{"type": "message", "content": [{"type": "output_text", "text": text, "annotations": []}]}],
            "usage": {"input_tokens": 11, "output_tokens": 7, "input_tokens_details": {"cached_tokens": 3}},
        })
        .to_string()
    }

    #[test]
    fn ask_sends_strict_schema_and_reads_items() {
        let items = r#"{"items":[{"kind":"gap","text":"반례가 빠졌다"}]}"#;
        let (url, server) = serve(vec![(200, String::new(), reply(items))]);
        let got = brain(&url).ask(&AskRequest::default());
        let req = &server.join().unwrap()[0];
        assert_eq!(req.line, "POST /v1/responses");
        assert_eq!(req.header("authorization"), Some(&*format!("Bearer {KEY}")));
        assert_eq!(req.body["model"], "gpt-test");
        assert_eq!(req.body["store"], false);
        assert_eq!(req.body["text"]["format"]["type"], "json_schema");
        assert_eq!(req.body["text"]["format"]["strict"], true);
        assert!(req.body.get("tools").is_none());
        let r = got.unwrap();
        assert_eq!(r.items.len(), 1);
        assert_eq!(
            (r.usage.input, r.usage.output, r.usage.cache_read),
            (11, 7, 3)
        );
    }

    #[test]
    fn search_has_no_schema_and_collects_seen_urls() {
        let body = json!({
            "status": "completed",
            "output": [
                {"type": "web_search_call", "action": {"type": "search", "sources": [{"type": "url", "url": "https://a.example/1"}]}},
                {"type": "message", "content": [{"type": "output_text", "text": "{\"cards\":[],\"next\":[]}",
                  "annotations": [{"type": "url_citation", "url": "https://b.example/2"}]}]},
            ],
            "usage": {"input_tokens": 1, "output_tokens": 1},
        });
        let (url, server) = serve(vec![(200, String::new(), body.to_string())]);
        let mut b = brain(&url);
        let raw =
            b.0.run(&Call {
                system: "s".into(),
                user: "u".into(),
                schema: None,
                search: true,
            })
            .unwrap();
        let req = &server.join().unwrap()[0];
        assert_eq!(req.body["tools"][0]["type"], "web_search");
        assert!(req.body.get("text").is_none());
        assert_eq!(raw.seen, vec!["https://a.example/1", "https://b.example/2"]);
        assert_eq!(raw.usage.searches, 1);
    }

    #[test]
    fn refusals_truncation_and_errors() {
        let refusal = json!({"status": "completed", "output": [{"type": "message", "content": [{"type": "refusal", "refusal": "no"}]}]});
        let cut = json!({"status": "incomplete", "incomplete_details": {"reason": "max_output_tokens"},
            "output": [{"type": "web_search_call"}], "usage": {"input_tokens": 9, "output_tokens": 4}});
        // 오류 글에 키가 섞여 와도 옮기지 않는다
        let err = json!({"error": {"message": format!("bad key {KEY}"), "type": "invalid_request_error", "code": null}});
        let (url, _s) = serve(vec![
            (200, String::new(), refusal.to_string()),
            (200, String::new(), cut.to_string()),
            (401, String::new(), err.to_string()),
            (500, String::new(), err.to_string()),
        ]);
        let mut b = brain(&url);
        let call = Call {
            system: "s".into(),
            user: "u".into(),
            schema: None,
            search: false,
        };
        assert_eq!(b.0.run(&call), Err(BrainError::Refused));
        assert!(matches!(b.0.run(&call), Err(BrainError::Malformed(_))));
        // 버린 답에 든 양도 센다
        assert_eq!(
            b.spent(),
            Usage {
                input: 9,
                output: 4,
                searches: 1,
                ..Default::default()
            }
        );
        assert_eq!(b.0.run(&call), Err(BrainError::Unauthorized));
        let e = b.0.run(&call).unwrap_err().to_string();
        assert!(
            e.contains("invalid_request_error") && !e.contains("sk-"),
            "{e}"
        );
    }

    #[test]
    fn models_keep_text_models_only() {
        let list = json!({"data": [
            {"id": "gpt-x"}, {"id": "o9-mini"}, {"id": "gpt-x-audio"}, {"id": "text-embedding-3"},
            {"id": "gpt-image-1"}, {"id": "omni-moderation"}, {"id": "dall-e-3"},
        ]});
        let (url, server) = serve(vec![(200, String::new(), list.to_string())]);
        let names = OpenAi::with(&url, Secret::new(KEY), "")
            .unwrap()
            .models()
            .unwrap();
        assert_eq!(names, vec!["gpt-x", "o9-mini"]);
        assert_eq!(server.join().unwrap()[0].line, "GET /v1/models");
    }

    #[test]
    fn paints_with_the_images_api() {
        use base64::Engine as _;
        let png = b"\x89PNG\r\n\x1a\nrest".to_vec();
        let ok = json!({"data": [{"b64_json": base64::engine::general_purpose::STANDARD.encode(&png)}],
            "usage": {"input_tokens": 12, "output_tokens": 300}});
        let blocked = json!({"error": {"message": "blocked", "type": "image_generation_user_error", "code": "moderation_blocked"}});
        let (url, server) = serve(vec![
            (200, String::new(), ok.to_string()),
            (400, String::new(), blocked.to_string()),
        ]);
        let mut b = Engine(OpenAi::with(&url, Secret::new(KEY), "gpt-image-x").unwrap());
        let p = b.paint("숲 속의 길").unwrap();
        assert_eq!(p.picture.bytes, png);
        assert_eq!((p.usage.input, p.usage.output), (12, 300));
        assert_eq!(b.paint("x"), Err(BrainError::Refused));
        let reqs = server.join().unwrap();
        assert_eq!(reqs[0].line, "POST /v1/images/generations");
        assert_eq!(reqs[0].body["model"], "gpt-image-x");
        assert_eq!(reqs[0].body["prompt"], "숲 속의 길");
        assert!(reqs[0].body.get("response_format").is_none());
    }

    #[test]
    fn connect_needs_keychain() {
        let keys = crate::keys::MemoryKeys::default();
        assert!(OpenAi::connect("m", &keys).is_err());
        keys.set(PROVIDER, &Secret::new(KEY)).unwrap();
        assert!(OpenAi::connect("m", &keys).is_ok());
    }
}
