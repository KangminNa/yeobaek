//! 사용자가 더한 AI 연결(`[ai.<id>]`): OpenAI 호환 API와 직접 적은 CLI 명령.
//!
//! - 키는 설정 파일이 아니라 키체인에 둔다(`ai:<id>`). 설정에는 키가 있는지만 적는다.
//! - 모델은 `<id>/<모델>`로 적는다. CLI는 모델을 명령이 정하므로 `<id>/default`다.
//! - 사용자의 글이 가는 곳이라, 암호화하지 않는 http는 이 컴퓨터와 사내망에서만 쓴다.

use std::collections::BTreeMap;
use std::net::ToSocketAddrs;

use reqwest::Url;
use serde::{Deserialize, Serialize};
use yeobaek_core::text::one_line;

use crate::compat::Compat;
use crate::engine::Engine;
use crate::keys::{KeyStore, Secret};
use crate::lookup::Looker;
use crate::tools::Custom;
use crate::verify::is_local;
use crate::{Brain, BrainError};

/// 더할 수 있는 수
pub const MAX_LINKS: usize = 20;
const NAME_CHARS: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Api,
    Cli,
}

/// 연결 하나. 키는 여기 없다
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    #[serde(default)]
    pub name: String,
    pub kind: Kind,
    /// API: `/chat/completions` 앞까지의 주소
    #[serde(default)]
    pub url: String,
    /// API: 키체인에 키가 있다
    #[serde(default)]
    pub keyed: bool,
    /// API: 직접 적은 모델 이름(목록을 주지 않는 곳). 없으면 빈 글
    #[serde(default)]
    pub model: String,
    /// CLI: 실행할 명령
    #[serde(default)]
    pub command: String,
}

pub type Links = BTreeMap<String, Link>;

/// 키체인 계정 이름
pub fn key_account(id: &str) -> String {
    format!("ai:{id}")
}

impl Link {
    /// 받아도 되는 연결인가. 다듬은 것을 돌려준다
    pub fn checked(&self) -> Result<Link, String> {
        let name = one_line(&self.name);
        if name.is_empty() || name.chars().count() > NAME_CHARS {
            return Err(format!("이름을 {NAME_CHARS}자 안으로 적어 주세요"));
        }
        Ok(match self.kind {
            Kind::Api => Link {
                name,
                kind: Kind::Api,
                url: base_url(&self.url)?,
                keyed: self.keyed,
                model: one_line(&self.model),
                command: String::new(),
            },
            Kind::Cli => {
                let command = one_line(&self.command);
                crate::tools::words(&command)?;
                Link {
                    name,
                    kind: Kind::Cli,
                    url: String::new(),
                    keyed: false,
                    model: String::new(),
                    command,
                }
            }
        })
    }

    /// 이 연결로 두뇌를 만든다
    pub fn connect(
        &self,
        id: &str,
        model: &str,
        keys: &dyn KeyStore,
    ) -> Result<Box<dyn Brain>, BrainError> {
        match self.kind {
            Kind::Api => {
                let key = if self.keyed {
                    let k = keys
                        .get(&key_account(id))
                        .map_err(|e| BrainError::Blocked(e.to_string()))?;
                    Some(k.ok_or_else(|| {
                        BrainError::Blocked(format!(
                            "\u{201c}{}\u{201d}의 키가 키체인에 없습니다. 설정에서 지우고 다시 추가해 주세요",
                            self.name
                        ))
                    })?)
                } else {
                    None
                };
                let c = Compat::new(&self.name, &self.url, key, model)?;
                Ok(Box::new(Engine(Looker::new(c)?)))
            }
            Kind::Cli => {
                let c = Custom::new(&self.name, &self.command)?;
                Ok(Box::new(Engine(Looker::new(c)?)))
            }
        }
    }
}

/// 더하기 전에 API에 한 번 물어 본다: 쓸 주소(빠진 `/v1`을 채운다)와 알릴 것
pub fn probe(l: &Link, key: Option<Secret>) -> Result<(String, Option<String>), String> {
    let list = |url: &str| {
        Compat::new(&l.name, url, key.clone(), &l.model)
            .and_then(|c| c.models())
            .and_then(|m| {
                if m.is_empty() && l.model.is_empty() {
                    return Err(BrainError::Unavailable(
                        "쓸 수 있는 모델이 없습니다. Ollama 같은 곳이면 모델을 먼저 받아 주세요"
                            .into(),
                    ));
                }
                Ok(())
            })
    };
    let first = match list(&l.url) {
        Ok(()) => return Ok((l.url.clone(), None)),
        Err(BrainError::Unauthorized) => {
            return Err(
                "키가 맞지 않습니다. 키가 필요한 곳인지, 끝까지 복사했는지 봐 주세요".into(),
            );
        }
        Err(e) => e,
    };
    if !l.url.ends_with("/v1") {
        let more = format!("{}/v1", l.url);
        match list(&more) {
            Ok(()) => return Ok((more, None)),
            Err(BrainError::Unauthorized) => {
                return Err(
                    "키가 맞지 않습니다. 키가 필요한 곳인지, 끝까지 복사했는지 봐 주세요".into(),
                );
            }
            Err(_) => {}
        }
    }
    if l.model.is_empty() {
        return Err(format!(
            "{first}. 모델 목록을 주지 않는 곳이면 모델 이름도 적어 주세요"
        ));
    }
    Ok((
        l.url.clone(),
        Some(format!(
            "추가했지만 모델 목록은 받지 못했습니다({first}). \u{201c}연결 확인\u{201d}을 눌러 되는지 봐 주세요"
        )),
    ))
}

/// 설정 파일에 적힌 연결로 잇는다
pub fn connect(id: &str, model: &str, keys: &dyn KeyStore) -> Result<Box<dyn Brain>, BrainError> {
    match crate::config::load_most().0.ai.get(id) {
        Some(l) => l.connect(id, model, keys),
        None if id.starts_with("ai-") => Err(BrainError::Blocked(
            "고른 AI 연결이 설정에 없습니다. 설정의 \u{201c}AI 연결\u{201d}에서 다시 골라 주세요"
                .into(),
        )),
        None => Err(BrainError::Unavailable(format!(
            "아직 연결하지 않은 회사입니다: {id}"
        ))),
    }
}

/// 이 컴퓨터나 사내망인가. 이름은 풀어서 본다
pub fn is_near(url: &Url) -> bool {
    match url.host() {
        Some(url::Host::Ipv4(ip)) => is_local(ip.into()),
        Some(url::Host::Ipv6(ip)) => is_local(ip.into()),
        Some(url::Host::Domain("localhost")) => true,
        Some(url::Host::Domain(d)) => (d, url.port_or_known_default().unwrap_or(80))
            .to_socket_addrs()
            .is_ok_and(|a| {
                let ips: Vec<_> = a.map(|s| s.ip()).collect();
                !ips.is_empty() && ips.into_iter().all(is_local)
            }),
        None => false,
    }
}

/// 주소를 다듬는다: 끝의 `/`와 `/chat/completions`를 떼고, 쓸 수 있는 주소인지 본다
pub fn base_url(raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("주소를 적어 주세요".into());
    }
    let u = Url::parse(raw).map_err(|_| "주소를 https:// 부터 적어 주세요")?;
    if !matches!(u.scheme(), "http" | "https") || u.host_str().is_none() {
        return Err("주소를 https:// 부터 적어 주세요".into());
    }
    if !u.username().is_empty() || u.password().is_some() {
        return Err("주소에 아이디나 비밀번호를 적을 수 없습니다. 키는 키 칸에 넣어 주세요".into());
    }
    if u.query().is_some() || u.fragment().is_some() {
        return Err("주소에서 ? 뒤를 지워 주세요. 키는 키 칸에 넣습니다".into());
    }
    if u.scheme() == "http" && !is_near(&u) {
        return Err("http 주소는 이 컴퓨터나 같은 네트워크에 있을 때만 씁니다. 인터넷에 있는 곳이면 https로 적어 주세요".into());
    }
    let s = u.as_str().trim_end_matches('/');
    let s = s.strip_suffix("/chat/completions").unwrap_or(s);
    Ok(s.trim_end_matches('/').to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn api(url: &str) -> Link {
        Link {
            name: " 우리 집  AI ".into(),
            kind: Kind::Api,
            url: url.into(),
            keyed: false,
            model: String::new(),
            command: "rm -rf".into(),
        }
    }

    #[test]
    fn addresses_are_tidied_and_plain_http_stays_near() {
        let l = api("https://openrouter.ai/api/v1/chat/completions")
            .checked()
            .unwrap();
        assert_eq!(l.url, "https://openrouter.ai/api/v1");
        assert_eq!(l.name, "우리 집 AI");
        assert_eq!(l.command, "", "API 연결에는 명령을 남기지 않는다");
        for ok in [
            "http://localhost:11434/v1/",
            "http://127.0.0.1:1234/v1",
            "http://192.168.0.7:8000/v1",
        ] {
            assert!(api(ok).checked().is_ok(), "{ok}");
        }
        for (bad, why) in [
            ("http://8.8.8.8/v1", "https로"),
            ("openrouter.ai/api/v1", "https://"),
            ("file:///etc/passwd", "https://"),
            ("https://me:pw@example.com/v1", "비밀번호"),
            ("https://example.com/v1?key=abc", "키 칸"),
            ("", "적어 주세요"),
        ] {
            let e = api(bad).checked().unwrap_err();
            assert!(e.contains(why), "{bad}: {e}");
            assert!(!e.contains("abc") && !e.contains("pw@"));
        }
    }

    #[test]
    fn probing_fills_in_v1_and_asks_for_a_model_when_there_is_no_list() {
        use crate::fake_http::serve;
        let reply = |s: u16, b: &str| (s, String::new(), b.to_string());
        let some = r#"{"data":[{"id":"qwen"}]}"#;
        let (url, h) = serve(vec![reply(404, "{}"), reply(200, some)]);
        assert_eq!(
            probe(&api(&url), None).unwrap(),
            (format!("{url}/v1"), None)
        );
        assert_eq!(h.join().unwrap()[1].line, "GET /v1/models");

        let (url, _h) = serve(vec![reply(404, "{}"), reply(404, "{}")]);
        assert!(probe(&api(&url), None).unwrap_err().contains("모델 이름도"));

        let (url, _h) = serve(vec![reply(404, "{}")]);
        let mut l = api(&format!("{url}/v1"));
        l.model = "m".into();
        let (at, note) = probe(&l, None).unwrap();
        assert_eq!(at, l.url);
        assert!(note.unwrap().contains("받지 못했습니다"));

        let (url, _h) = serve(vec![reply(401, "{}")]);
        assert!(probe(&api(&url), None).unwrap_err().contains("키가 맞지"));
        let (url, _h) = serve(vec![reply(200, r#"{"data":[]}"#)]);
        assert!(
            probe(&api(&format!("{url}/v1")), None)
                .unwrap_err()
                .contains("모델이 없습니다")
        );
    }

    #[test]
    fn a_keyed_link_without_its_key_says_what_to_do() {
        let mut l = api("https://example.com/v1");
        l.keyed = true;
        let keys = crate::keys::MemoryKeys::default();
        let e = l.connect("ai-1", "m", &keys).err().unwrap().to_string();
        assert!(e.contains("키체인에 없습니다"), "{e}");
        assert_eq!(key_account("ai-1"), "ai:ai-1");
    }
}
