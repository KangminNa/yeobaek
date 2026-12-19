//! 설정 파일 `~/.config/yeobaek/config.toml`(`XDG_CONFIG_HOME`이 있으면 그 아래). 비밀 정보는 없다.
//! 앱과 터미널(`yeobaek ask`)이 같이 읽는다.
//!
//! ```toml
//! [models]
//! chat = "anthropic/claude-opus-5-5"
//! auto = "anthropic/claude-opus-5-5"
//! make = "anthropic/claude-opus-5-5"   # /써줘
//!
//! [budget]               # 자동 수집(차면 보내기)에만 걸린다. 직접 묻기는 막지 않는다
//! auto_tokens_per_day = 200000
//! auto_searches_per_day = 50
//! ```

use std::path::PathBuf;

use serde::Deserialize;

use crate::Usage;
use crate::proxy::Models;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Config {
    pub models: Models,
    pub budget: Budget,
}

/// 하루 한도. 자동 수집에만 건다
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Budget {
    /// 입력 + 출력 토큰
    pub auto_tokens_per_day: u64,
    pub auto_searches_per_day: u64,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            auto_tokens_per_day: 200_000,
            auto_searches_per_day: 50,
        }
    }
}

impl Budget {
    /// 오늘 쓴 양이 한도에 닿았나
    pub fn reached(&self, today: &Usage) -> bool {
        today.input + today.output >= self.auto_tokens_per_day
            || today.searches >= self.auto_searches_per_day
    }
}

/// 설정 파일을 읽는다. 없으면 기본값
pub fn load() -> Result<Config, String> {
    let Some(path) = path() else {
        return Ok(Config::default());
    };
    match std::fs::read_to_string(&path) {
        Ok(raw) => parse(&raw).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

pub fn parse(raw: &str) -> Result<Config, String> {
    toml::from_str(raw).map_err(|e| e.to_string())
}

pub fn path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|h| h.join(".config")))?;
    Some(base.join("yeobaek").join("config.toml"))
}

/// 글과 상관없는 기록(자동 수집 사용량, 글 없이 묻기)이 가는 폴더
pub fn data_dir() -> Result<PathBuf, String> {
    dirs::data_dir()
        .map(|d| d.join("yeobaek"))
        .ok_or_else(|| "앱 데이터 폴더를 찾지 못했습니다".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proxy::DEFAULT_MODEL;

    #[test]
    fn defaults_and_overrides() {
        let c = parse("").unwrap();
        assert_eq!(c.models.chat, DEFAULT_MODEL);
        assert_eq!(c.budget, Budget::default());
        let c =
            parse("[models]\nchat = \"mock/echo\"\n[budget]\nauto_searches_per_day = 3\n").unwrap();
        assert_eq!(c.models.chat, "mock/echo");
        assert_eq!(c.models.auto, DEFAULT_MODEL);
        assert_eq!(c.budget.auto_searches_per_day, 3);
        assert_eq!(c.budget.auto_tokens_per_day, 200_000);
    }

    #[test]
    fn budget_counts_tokens_and_searches() {
        let b = Budget {
            auto_tokens_per_day: 100,
            auto_searches_per_day: 2,
        };
        let mut u = Usage {
            input: 60,
            output: 30,
            ..Default::default()
        };
        assert!(!b.reached(&u));
        u.output = 40;
        assert!(b.reached(&u));
        let u = Usage {
            searches: 2,
            ..Default::default()
        };
        assert!(b.reached(&u));
    }
}
