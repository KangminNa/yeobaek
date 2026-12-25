//! 모델 회사 키. OS 키체인(macOS 키체인, Windows 자격 증명 관리자, Linux Secret Service)에만 둔다.
//!
//! 규칙(기획서 "자격 증명을 소유하지 않는다"):
//! - 회사마다 키체인 항목 하나(`서비스 = yeobaek`, `계정 = 회사 이름`).
//! - 설정 파일, 기록 DB, 로그, 오류 문구 어디에도 키를 쓰지 않는다. [`Secret`]은 `Debug`로 찍어도 키가 나오지 않고 `Display`가 없다.
//! - 키체인에 키가 없으면 SDK가 찾는 곳(`ANTHROPIC_API_KEY` 등)을 그대로 쓴다. 여백은 그 값을 읽지 않는다.

use std::collections::HashMap;
use std::fmt;
use std::sync::Mutex;

use serde::Serialize;

use crate::BrainError;

/// 키체인 서비스 이름
pub const SERVICE: &str = "yeobaek";

/// 키. 찍어도 값이 보이지 않는다
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(s: impl Into<String>) -> Self {
        Self(s.into())
    }

    /// SDK에 넘길 때만 쓴다
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(…)")
    }
}

/// 키체인을 쓸 수 없거나 실패했다. 문구에 키는 없다
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyError(pub String);

impl fmt::Display for KeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "키체인: {}", self.0)
    }
}

pub trait KeyStore: Send + Sync {
    fn get(&self, provider: &str) -> Result<Option<Secret>, KeyError>;
    fn set(&self, provider: &str, key: &Secret) -> Result<(), KeyError>;
    /// 없으면 아무것도 하지 않는다
    fn delete(&self, provider: &str) -> Result<(), KeyError>;
}

/// OS 키체인
pub struct OsKeychain;

impl OsKeychain {
    fn entry(provider: &str) -> Result<keyring::Entry, KeyError> {
        keyring::Entry::new(SERVICE, provider).map_err(store_error)
    }
}

/// keyring 오류 문구에는 키가 들어가지 않는다(항목 이름과 저장소 이유만)
fn store_error(e: keyring::Error) -> KeyError {
    KeyError(match e {
        keyring::Error::NoDefaultStore | keyring::Error::NoStorageAccess(_) => {
            "이 컴퓨터의 키체인을 열지 못했습니다".into()
        }
        keyring::Error::PlatformFailure(_) => "키체인이 요청을 거절했습니다".into(),
        other => other.to_string(),
    })
}

impl KeyStore for OsKeychain {
    fn get(&self, provider: &str) -> Result<Option<Secret>, KeyError> {
        match Self::entry(provider)?.get_password() {
            Ok(k) => Ok(Some(Secret(k))),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(store_error(e)),
        }
    }

    fn set(&self, provider: &str, key: &Secret) -> Result<(), KeyError> {
        Self::entry(provider)?
            .set_password(key.expose())
            .map_err(store_error)
    }

    fn delete(&self, provider: &str) -> Result<(), KeyError> {
        match Self::entry(provider)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(store_error(e)),
        }
    }
}

/// 시험용 키체인(메모리)
#[derive(Default)]
pub struct MemoryKeys(Mutex<HashMap<String, Secret>>);

impl MemoryKeys {
    pub fn is_empty(&self) -> bool {
        self.0.lock().unwrap().is_empty()
    }
}

impl KeyStore for MemoryKeys {
    fn get(&self, provider: &str) -> Result<Option<Secret>, KeyError> {
        Ok(self.0.lock().unwrap().get(provider).cloned())
    }
    fn set(&self, provider: &str, key: &Secret) -> Result<(), KeyError> {
        self.0
            .lock()
            .unwrap()
            .insert(provider.to_string(), key.clone());
        Ok(())
    }
    fn delete(&self, provider: &str) -> Result<(), KeyError> {
        self.0.lock().unwrap().remove(provider);
        Ok(())
    }
}

/// 두뇌가 쓸 키가 어디서 오나(화면에 보여줄 것. 키 자체는 보여주지 않는다)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum KeySource {
    /// 여백이 키체인에 넣은 키
    Keychain,
    /// 환경 변수(`ANTHROPIC_API_KEY`, `ANTHROPIC_AUTH_TOKEN`). 값은 읽지 않고 있는지만 본다
    Environment,
    Missing,
}

/// 회사의 키가 어디 있나. 키체인을 열지 못해도 환경 변수는 본다
pub fn source(store: &dyn KeyStore, provider: &str) -> KeySource {
    if matches!(store.get(provider), Ok(Some(_))) {
        return KeySource::Keychain;
    }
    if provider == "anthropic"
        && ["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"]
            .iter()
            .any(|v| std::env::var_os(v).is_some_and(|s| !s.is_empty()))
    {
        return KeySource::Environment;
    }
    KeySource::Missing
}

/// 그 회사 키가 없어 부르지 못했다. 다시 해도 같으니 사람이 할 일을 말한다
pub fn missing(name: &str) -> BrainError {
    BrainError::Blocked(format!(
        "{name} API 키가 없습니다. 설정에서 키를 넣거나 다른 모델(키 없이 쓰는 Claude Code 등)을 골라 주세요"
    ))
}

/// 키를 넣을 수 있는 회사: (키체인 계정 이름, 보여줄 이름, 키 머리)
pub const PROVIDERS: [(&str, &str, &str); 3] = [
    ("anthropic", "Anthropic", "sk-ant-"),
    ("openai", "OpenAI", "sk-"),
    ("google", "Google", ""),
];

/// 넣은 글이 그 회사 키 꼴인가. 아니면 무엇이 틀렸는지(키는 문구에 넣지 않는다)
pub fn check_shape(provider: &str, raw: &str) -> Result<Secret, String> {
    let Some((_, name, head)) = PROVIDERS.iter().find(|(p, _, _)| *p == provider) else {
        return Err("키를 넣을 수 없는 회사입니다".into());
    };
    let k = raw.trim();
    if k.is_empty() {
        return Err("키를 넣어 주세요".into());
    }
    if k.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("키 가운데에 띄어쓰기나 줄바꿈이 있습니다".into());
    }
    if !k.is_ascii() {
        return Err("키에 영문, 숫자, 기호가 아닌 글자가 있습니다".into());
    }
    if !k.starts_with(head) {
        return Err(format!("{name} API 키는 {head} 로 시작합니다"));
    }
    // OpenAI 키 머리(sk-)는 Anthropic 키(sk-ant-)도 받으므로 따로 막는다
    if provider == "openai" && k.starts_with("sk-ant-") {
        return Err("Anthropic 키입니다. Anthropic 칸에 넣어 주세요".into());
    }
    if k.len() < 24 {
        return Err("키가 너무 짧습니다. 끝까지 복사했는지 봐 주세요".into());
    }
    Ok(Secret(k.to_string()))
}

/// 넣은 글이 Anthropic API 키 꼴인가
pub fn check_anthropic_shape(raw: &str) -> Result<Secret, String> {
    check_shape("anthropic", raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "sk-ant-api03-abcdefghijklmnopqrstuvwxyz";

    #[test]
    fn secret_never_prints() {
        let s = Secret::new(KEY);
        assert_eq!(format!("{s:?}"), "Secret(…)");
        assert!(!format!("{:?}", Some(&s)).contains("sk-ant"));
    }

    #[test]
    fn shape_check_explains_without_echoing_the_key() {
        assert!(check_anthropic_shape(&format!("  {KEY}\n")).is_ok());
        for bad in [
            "",
            "sk-ant-short",
            "sk-proj-1234567890abcdefghijkl",
            "sk-ant-api03 abc defghijklmnopqrstuvwxyz",
        ] {
            let e = check_anthropic_shape(bad).unwrap_err();
            assert!(bad.is_empty() || !e.contains(bad), "{e}");
        }
    }

    #[test]
    fn shapes_per_provider() {
        assert!(check_shape("openai", "sk-proj-abcdefghijklmnopqrstuvwxyz").is_ok());
        assert!(
            check_shape("openai", KEY)
                .unwrap_err()
                .contains("Anthropic 칸")
        );
        assert!(check_shape("google", "AIzaSyabcdefghijklmnopqrstuvwxyz012").is_ok());
        assert!(check_shape("google", "짧은키").is_err());
        assert!(check_shape("mock", KEY).is_err());
        assert!(check_shape("anthropic", "sk-proj-abcdefghijklmnopqrstuvwxyz").is_err());
    }

    #[test]
    fn memory_store_and_source() {
        let m = MemoryKeys::default();
        // 회사 이름이 anthropic이 아니면 환경 변수는 보지 않는다
        assert_eq!(source(&m, "openai"), KeySource::Missing);
        m.set("openai", &Secret::new("k")).unwrap();
        assert_eq!(source(&m, "openai"), KeySource::Keychain);
        m.delete("openai").unwrap();
        m.delete("openai").unwrap();
        assert_eq!(source(&m, "openai"), KeySource::Missing);
    }
}
