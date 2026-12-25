//! Google 연결(Gemini API `generateContent`). 키는 키체인에만 둔다(직접 HTTP로 부르므로).
//!
//! - 구조화 출력은 `responseMimeType = application/json`, `responseJsonSchema`로 보낸다.
//! - 웹 검색은 `google_search` 도구로 켜고, 이때는 스키마를 쓰지 않는다([`crate::engine`] 참고).
//! - 검색 출처(`groundingChunks[].web.uri`)는 Google 경유 주소다. 넘겨주기를 따라가지 않는 요청으로
//!   `Location`만 읽어 실제 주소로 바꾼다. 바꾸지 못한 주소는 본 주소에 넣지 않는다(그 주소를 단 카드는 출처 확인에서 빠진다).

use reqwest::blocking::Client;
use reqwest::redirect::Policy;
use serde_json::{Value, json};

use crate::engine::{Backend, Call, Raw, http_error};
use crate::keys::{KeyStore, Secret};
use crate::openai::{http, send_error};
use crate::{BrainError, Usage};

pub const PROVIDER: &str = "google";
const BASE: &str = "https://generativelanguage.googleapis.com";
const REDIRECT: &str = "https://vertexaisearch.cloud.google.com/grounding-api-redirect/";
const MAX_OUTPUT: u64 = 16_000;
/// 한 호출에서 실제 주소로 바꿀 경유 주소 수
const MAX_RESOLVE: usize = 12;

pub struct Google {
    http: Client,
    /// 넘겨주기를 따라가지 않는다
    peek: Client,
    base: String,
    redirect: String,
    key: Secret,
    model: String,
    /// 지난 부름에 든 양([`Backend::spent`])
    spent: Usage,
}

impl Google {
    pub fn connect(model: impl Into<String>, keys: &dyn KeyStore) -> Result<Self, BrainError> {
        match keys.get(PROVIDER) {
            Ok(Some(k)) => Self::with(BASE, REDIRECT, k, model),
            _ => Err(BrainError::Unavailable(
                "Google 키가 없습니다. 설정에서 넣어 주세요".into(),
            )),
        }
    }

    pub fn with(
        base: &str,
        redirect: &str,
        key: Secret,
        model: impl Into<String>,
    ) -> Result<Self, BrainError> {
        let peek = Client::builder()
            .redirect(Policy::none())
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .map_err(|_| BrainError::Unavailable("HTTP 연결을 만들지 못했습니다".into()))?;
        Ok(Self {
            http: http()?,
            peek,
            base: base.trim_end_matches('/').to_string(),
            redirect: redirect.to_string(),
            key,
            model: model.into(),
            spent: Usage::default(),
        })
    }

    fn body(&self, call: &Call) -> Value {
        let mut config = json!({ "maxOutputTokens": MAX_OUTPUT });
        if let Some((_, schema)) = call.wire_schema() {
            config["responseMimeType"] = json!("application/json");
            config["responseJsonSchema"] = schema.clone();
        }
        let mut body = json!({
            "systemInstruction": { "parts": [{ "text": call.system }] },
            "contents": [{ "role": "user", "parts": [{ "text": call.user }] }],
            "generationConfig": config,
        });
        if call.search {
            body["tools"] = json!([{ "google_search": {} }]);
        }
        body
    }

    fn get(&self, path: &str) -> Result<Value, BrainError> {
        let r = self
            .http
            .get(format!("{}{path}", self.base))
            .header("x-goog-api-key", self.key.expose())
            .send()
            .map_err(send_error)?;
        read(r)
    }

    pub fn check(&self) -> Result<(), BrainError> {
        self.get("/v1beta/models?pageSize=1").map(|_| ())
    }

    /// 글을 쓸 수 있는 모델 이름(`generateContent`를 받는 것만)
    pub fn models(&self) -> Result<Vec<String>, BrainError> {
        Ok(self.lists()?.0)
    }

    /// (글 모델, 그림 모델). 둘 다 `generateContent`를 받는 Gemini 모델이고, 그림 모델은 이름에 image가 있다
    pub fn lists(&self) -> Result<(Vec<String>, Vec<String>), BrainError> {
        let v = self.get("/v1beta/models?pageSize=1000")?;
        let names: Vec<&str> = v["models"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|m| {
                m["supportedGenerationMethods"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(|x| x == "generateContent"))
            })
            .filter_map(|m| m["name"].as_str())
            .map(|n| n.trim_start_matches("models/"))
            .filter(|n| n.starts_with("gemini-"))
            .collect();
        let mut text: Vec<String> = names
            .iter()
            .filter(|n| {
                !["image", "tts", "embedding", "live", "audio"]
                    .iter()
                    .any(|o| n.contains(o))
            })
            .map(|s| s.to_string())
            .collect();
        let mut image: Vec<String> = names
            .iter()
            .filter(|n| n.contains("image"))
            .map(|s| s.to_string())
            .collect();
        text.sort();
        image.sort();
        Ok((text, image))
    }

    /// 경유 주소를 실제 주소로. 경유 주소가 아니면 그대로 둔다
    fn resolve(&self, uri: &str) -> Option<String> {
        if !uri.starts_with(&self.redirect) {
            return Some(uri.to_string());
        }
        let r = self.peek.get(uri).send().ok()?;
        if !r.status().is_redirection() {
            return None;
        }
        let to = r.headers().get("location")?.to_str().ok()?;
        (to.starts_with("https://") || to.starts_with("http://")).then(|| to.to_string())
    }
}

/// 답을 JSON으로. 실패 상태면 오류 종류만 남긴다
fn read(r: reqwest::blocking::Response) -> Result<Value, BrainError> {
    let status = r.status().as_u16();
    let v: Value = crate::engine::body_json(r)?;
    if (200..300).contains(&status) {
        return Ok(v);
    }
    let err = &v["error"];
    let reason = err["details"]
        .as_array()
        .into_iter()
        .flatten()
        .find_map(|d| d["reason"].as_str());
    // 틀린 키는 400 API_KEY_INVALID로 온다. 403(API를 켜지 않음 등)은 키가 맞을 수 있다
    if reason == Some("API_KEY_INVALID") {
        return Err(BrainError::Unauthorized);
    }
    Err(http_error(status, reason.or(err["status"].as_str())))
}

/// 든 양. 답을 버리게 되어도 센다
fn used(v: &Value) -> Usage {
    let u = &v["usageMetadata"];
    let n = |k: &str| u[k].as_u64().unwrap_or(0);
    Usage {
        input: n("promptTokenCount"),
        // 생각 토큰도 출력으로 값을 낸다
        output: n("candidatesTokenCount") + n("thoughtsTokenCount"),
        cache_read: n("cachedContentTokenCount"),
        searches: v["candidates"][0]["groundingMetadata"]["webSearchQueries"]
            .as_array()
            .map_or(0, |a| a.len() as u64),
    }
}

/// 글, 경유 주소 목록, 사용량
fn parse(v: &Value) -> Result<(Raw, Vec<String>), BrainError> {
    if v["promptFeedback"]["blockReason"].is_string() {
        return Err(BrainError::Refused);
    }
    let c = &v["candidates"][0];
    match c["finishReason"].as_str() {
        Some("STOP") | None => {}
        Some("MAX_TOKENS") => {
            return Err(BrainError::Malformed(
                "답이 길이 한도에서 잘렸습니다".into(),
            ));
        }
        Some("SAFETY" | "RECITATION" | "BLOCKLIST" | "PROHIBITED_CONTENT" | "SPII") => {
            return Err(BrainError::Refused);
        }
        Some(_) => return Err(BrainError::Malformed("답이 끝까지 오지 않았습니다".into())),
    }
    let mut raw = Raw {
        usage: used(v),
        ..Default::default()
    };
    for p in c["content"]["parts"].as_array().into_iter().flatten() {
        if p["thought"] == true {
            continue;
        }
        if let Some(t) = p["text"].as_str() {
            raw.text.push_str(t);
        }
    }
    let g = &c["groundingMetadata"];
    let uris = g["groundingChunks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|ch| ch["web"]["uri"].as_str())
        .map(String::from)
        .collect();
    Ok((raw, uris))
}

impl Backend for Google {
    fn name(&self) -> &str {
        PROVIDER
    }

    fn model(&self) -> &str {
        &self.model
    }

    fn run(&mut self, call: &Call) -> Result<Raw, BrainError> {
        let r = self
            .http
            .post(format!(
                "{}/v1beta/models/{}:generateContent",
                self.base, self.model
            ))
            .header("x-goog-api-key", self.key.expose())
            .header("content-type", "application/json")
            .body(self.body(call).to_string())
            .send()
            .map_err(send_error)?;
        let v = read(r)?;
        self.spent = used(&v);
        let (mut raw, uris) = parse(&v)?;
        let mut uris: Vec<String> = uris;
        uris.dedup();
        raw.seen = uris
            .iter()
            .take(MAX_RESOLVE)
            .filter_map(|u| self.resolve(u))
            .collect();
        raw.seen.sort();
        raw.seen.dedup();
        Ok(raw)
    }

    fn spent(&mut self) -> Usage {
        std::mem::take(&mut self.spent)
    }

    fn paint(&mut self, prompt: &str) -> Result<crate::block::Painted, BrainError> {
        let body = json!({
            "contents": [{ "role": "user", "parts": [{ "text": prompt }] }],
            "generationConfig": { "responseModalities": ["TEXT", "IMAGE"] },
        });
        let r = self
            .http
            .post(format!(
                "{}/v1beta/models/{}:generateContent",
                self.base, self.model
            ))
            .header("x-goog-api-key", self.key.expose())
            .header("content-type", "application/json")
            .body(body.to_string())
            .send()
            .map_err(send_error)?;
        picture_of(&read(r)?)
    }
}

pub fn check_key(key: &Secret) -> Result<(), BrainError> {
    Google::with(BASE, REDIRECT, key.clone(), "")?.check()
}

/// (글 모델, 그림 모델)
pub fn list_models(keys: &dyn KeyStore) -> Result<(Vec<String>, Vec<String>), BrainError> {
    Google::connect("", keys)?.lists()
}

/// 그림 답에서 그림 바이트를 꺼낸다
fn picture_of(v: &Value) -> Result<crate::block::Painted, BrainError> {
    use base64::Engine as _;
    if v["promptFeedback"]["blockReason"].is_string() {
        return Err(BrainError::Refused);
    }
    let c = &v["candidates"][0];
    if let Some(
        "SAFETY"
        | "IMAGE_SAFETY"
        | "PROHIBITED_CONTENT"
        | "IMAGE_PROHIBITED_CONTENT"
        | "BLOCKLIST"
        | "SPII"
        | "RECITATION"
        | "IMAGE_RECITATION",
    ) = c["finishReason"].as_str()
    {
        return Err(BrainError::Refused);
    }
    let data = c["content"]["parts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["thought"] != true)
        .find_map(|p| {
            let d = &p["inlineData"];
            d["mimeType"]
                .as_str()
                .filter(|m| m.starts_with("image/"))
                .and(d["data"].as_str())
        })
        .ok_or_else(|| BrainError::Malformed("그림이 오지 않았습니다".into()))?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|_| BrainError::Malformed("그림을 읽지 못했습니다".into()))?;
    let u = &v["usageMetadata"];
    let n = |k: &str| u[k].as_u64().unwrap_or(0);
    Ok(crate::block::Painted {
        picture: crate::block::Picture {
            bytes,
            mime: String::new(),
        },
        usage: crate::Usage {
            input: n("promptTokenCount"),
            output: n("candidatesTokenCount") + n("thoughtsTokenCount"),
            ..Default::default()
        },
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::engine::Engine;
    use crate::fake_http::serve;
    use crate::{Brain, ReviewRequest};

    const KEY: &str = "AIzaTestKeyabcdefghijklmnopqrstuvwxyz";

    fn call(search: bool) -> Call {
        Call {
            system: "s".into(),
            user: "u".into(),
            schema: (!search).then(|| ("review", crate::wire::review_schema())),
            search,
        }
    }

    #[test]
    fn structured_call_shape_and_reading() {
        let reply = json!({
            "candidates": [{"finishReason": "STOP", "content": {"parts": [
                {"text": "생각", "thought": true},
                {"text": "{\"critiques\":[]}"},
            ]}}],
            "usageMetadata": {"promptTokenCount": 9, "candidatesTokenCount": 4, "thoughtsTokenCount": 2},
        });
        let (url, server) = serve(vec![(200, String::new(), reply.to_string())]);
        let mut b = Engine(Google::with(&url, REDIRECT, Secret::new(KEY), "gemini-test").unwrap());
        let r = b.review(&ReviewRequest::default());
        let req = &server.join().unwrap()[0];
        assert_eq!(req.line, "POST /v1beta/models/gemini-test:generateContent");
        assert_eq!(req.header("x-goog-api-key"), Some(KEY));
        assert!(!req.line.contains(KEY));
        let cfg = &req.body["generationConfig"];
        assert_eq!(cfg["responseMimeType"], "application/json");
        assert!(cfg["responseJsonSchema"].is_object());
        assert!(req.body.get("tools").is_none());
        let r = r.unwrap();
        assert!(r.critiques.is_empty());
        assert_eq!((r.usage.input, r.usage.output), (9, 6));
    }

    #[test]
    fn search_resolves_redirects_without_following() {
        // 경유 주소를 맡는 서버를 먼저 띄워 주소를 안다
        let (hop, hops) = serve(vec![
            (
                302,
                "location: https://real.example/page\r\n".into(),
                "{}".into(),
            ),
            (404, String::new(), "{}".into()),
        ]);
        let redirect = format!("{hop}/grounding-api-redirect/");
        let api = json!({
            "candidates": [{"finishReason": "STOP",
                "content": {"parts": [{"text": "{\"cards\":[],\"next\":[]}"}]},
                "groundingMetadata": {"webSearchQueries": ["q"], "groundingChunks": [
                    {"web": {"uri": format!("{redirect}abc"), "title": "a"}},
                    {"web": {"uri": format!("{redirect}gone"), "title": "b"}},
                    {"web": {"uri": "https://plain.example/x", "title": "c"}},
                ]}}],
        });
        let (url, server) = serve(vec![(200, String::new(), api.to_string())]);
        let mut g = Google::with(&url, &redirect, Secret::new(KEY), "m").unwrap();
        let raw = g.run(&call(true)).unwrap();
        let req = &server.join().unwrap()[0];
        assert_eq!(req.body["tools"][0], json!({"google_search": {}}));
        assert!(
            req.body["generationConfig"]
                .get("responseJsonSchema")
                .is_none()
        );
        // 넘겨준 곳만 남고, 넘겨주지 않은 경유 주소는 빠진다
        assert_eq!(
            raw.seen,
            vec!["https://plain.example/x", "https://real.example/page"]
        );
        assert_eq!(raw.usage.searches, 1);
        let h = hops.join().unwrap();
        assert_eq!(h[0].line, "GET /grounding-api-redirect/abc");
        // 경유 주소에는 키를 보내지 않는다
        assert!(h.iter().all(|g| g.header("x-goog-api-key").is_none()));
    }

    #[test]
    fn refusals_truncation_and_errors() {
        let blocked = json!({"promptFeedback": {"blockReason": "SAFETY"}});
        let cut = json!({"candidates": [{"finishReason": "MAX_TOKENS", "content": {"parts": []}}],
            "usageMetadata": {"promptTokenCount": 9, "thoughtsTokenCount": 4}});
        let bad_key = json!({"error": {"code": 400, "message": format!("key {KEY} bad"), "status": "INVALID_ARGUMENT",
            "details": [{"@type": "type.googleapis.com/google.rpc.ErrorInfo", "reason": "API_KEY_INVALID"}]}});
        let other =
            json!({"error": {"code": 500, "message": format!("key {KEY}"), "status": "INTERNAL"}});
        let (url, _s) = serve(vec![
            (200, String::new(), blocked.to_string()),
            (200, String::new(), cut.to_string()),
            (400, String::new(), bad_key.to_string()),
            (500, String::new(), other.to_string()),
        ]);
        let mut g = Google::with(&url, REDIRECT, Secret::new(KEY), "m").unwrap();
        assert_eq!(g.run(&call(false)), Err(BrainError::Refused));
        assert!(matches!(g.run(&call(false)), Err(BrainError::Malformed(_))));
        // 버린 답에 든 양도 센다
        assert_eq!(
            g.spent(),
            Usage {
                input: 9,
                output: 4,
                searches: 0,
                ..Default::default()
            }
        );
        assert_eq!(g.run(&call(false)), Err(BrainError::Unauthorized));
        let e = g.run(&call(false)).unwrap_err().to_string();
        assert!(e.contains("INTERNAL") && !e.contains("AIza"), "{e}");
    }

    #[test]
    fn paints_with_inline_data() {
        use base64::Engine as _;
        let jpg = vec![0xFF, 0xD8, 0xFF, 0xE0, 1, 2, 3];
        let ok = json!({"candidates": [{"finishReason": "STOP", "content": {"parts": [
            {"text": "여기 그림입니다"},
            {"inlineData": {"mimeType": "image/jpeg", "data": base64::engine::general_purpose::STANDARD.encode(&jpg)}},
        ]}}], "usageMetadata": {"promptTokenCount": 5, "candidatesTokenCount": 1290}});
        let unsafe_ =
            json!({"candidates": [{"finishReason": "IMAGE_SAFETY", "content": {"parts": []}}]});
        let text_only = json!({"candidates": [{"finishReason": "STOP", "content": {"parts": [{"text": "못 그립니다"}]}}]});
        let (url, server) = serve(vec![
            (200, String::new(), ok.to_string()),
            (200, String::new(), unsafe_.to_string()),
            (200, String::new(), text_only.to_string()),
        ]);
        let mut g =
            Engine(Google::with(&url, REDIRECT, Secret::new(KEY), "gemini-x-image").unwrap());
        let p = g.paint("바다").unwrap();
        assert_eq!(p.picture.bytes, jpg);
        assert_eq!(p.usage.output, 1290);
        assert_eq!(g.paint("x"), Err(BrainError::Refused));
        assert!(matches!(g.paint("x"), Err(BrainError::Malformed(_))));
        let req = &server.join().unwrap()[0];
        assert_eq!(
            req.line,
            "POST /v1beta/models/gemini-x-image:generateContent"
        );
        assert_eq!(
            req.body["generationConfig"]["responseModalities"],
            json!(["TEXT", "IMAGE"])
        );
        assert!(
            req.body.get("systemInstruction").is_none(),
            "그림에는 요청 글만 간다"
        );
    }

    #[test]
    fn models_keep_generate_content_text_models() {
        let list = json!({"models": [
            {"name": "models/gemini-x", "supportedGenerationMethods": ["generateContent", "countTokens"]},
            {"name": "models/gemini-x-image", "supportedGenerationMethods": ["generateContent"]},
            {"name": "models/gemini-embedding-1", "supportedGenerationMethods": ["embedContent"]},
            {"name": "models/gemma-3", "supportedGenerationMethods": ["generateContent"]},
        ]});
        let (url, server) = serve(vec![(200, String::new(), list.to_string())]);
        let names = Google::with(&url, REDIRECT, Secret::new(KEY), "")
            .unwrap()
            .models()
            .unwrap();
        assert_eq!(names, vec!["gemini-x"]);
        assert_eq!(
            server.join().unwrap()[0].line,
            "GET /v1beta/models?pageSize=1000"
        );
    }
}
