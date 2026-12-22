//! 설정 파일 `~/.config/yeobaek/config.toml`(`XDG_CONFIG_HOME`이 있으면 그 아래). 비밀 정보는 없다.
//! 앱과 터미널(`yeobaek ask`)이 같이 읽는다.
//!
//! ```toml
//! [models]
//! chat = "anthropic/claude-opus-5-5"
//! auto = "anthropic/claude-opus-5-5"
//! make = "anthropic/claude-opus-5-5"   # 써줘
//!
//! [budget]               # 자동 수집(차면 보내기)에만 걸린다. 직접 묻기는 막지 않는다
//! auto_tokens_per_day = 200000
//! auto_searches_per_day = 50
//!
//! [library]
//! root = "/Users/me/여백"   # 첫 실행에서 고른 서재. 없으면 첫 실행 화면을 띄운다
//!
//! [import]
//! claude_code = true       # Claude Code 지난 대화 가져오기(기본 꺼짐). 켜 두면 앱을 열 때 새 대화를 더 가져온다
//! ```
//!
//! 앱이 이 파일을 고칠 때(첫 실행, 설정)는 바꾼 값만 바꾸고 주석과 다른 값은 그대로 둔다([`update`]).

use std::path::{Path, PathBuf};

use serde::Deserialize;
use toml_edit::{DocumentMut, Item, value};

use crate::Usage;
use crate::proxy::Models;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Config {
    pub models: Models,
    pub budget: Budget,
    pub library: LibraryConfig,
    pub import: ImportConfig,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct LibraryConfig {
    /// 서재 뿌리. 없으면 아직 첫 실행 전이다
    pub root: Option<PathBuf>,
}

/// 지난 대화 가져오기. 출처마다 사용자가 켠다(기본 꺼짐)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct ImportConfig {
    pub claude_code: bool,
}

/// 설정에서 바꿀 값 하나
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Models(Models),
    LibraryRoot(PathBuf),
    ImportClaudeCode(bool),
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

/// 설정 파일의 값을 바꾼다. 바꾼 값 말고는 글자 하나 건드리지 않는다(주석, 순서, 모르는 값).
/// 임시 파일에 쓰고 바꿔 끼운다. 비밀 정보는 받지 않는다(키는 [`crate::keys`])
pub fn update(changes: &[Change]) -> Result<Config, String> {
    let path = path().ok_or("설정 폴더를 찾지 못했습니다")?;
    update_at(&path, changes)
}

pub fn update_at(path: &Path, changes: &[Change]) -> Result<Config, String> {
    let err = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    let raw = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(err(&e)),
    };
    let next = apply(&raw, changes).map_err(|e| err(&e))?;
    let config = parse(&next).map_err(|e| err(&e))?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| err(&e))?;
    }
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, &next).map_err(|e| err(&e))?;
    std::fs::rename(&tmp, path).map_err(|e| err(&e))?;
    Ok(config)
}

/// 글로 된 설정에 바꿀 값을 넣는다
pub fn apply(raw: &str, changes: &[Change]) -> Result<String, String> {
    let mut doc: DocumentMut = raw
        .parse()
        .map_err(|e: toml_edit::TomlError| e.to_string())?;
    for c in changes {
        match c {
            Change::Models(m) => {
                let t = table(&mut doc, "models")?;
                t["chat"] = value(&m.chat);
                t["auto"] = value(&m.auto);
                t["make"] = value(&m.make);
                t["photo"] = value(&m.photo);
            }
            Change::LibraryRoot(p) => {
                let s = p.to_str().ok_or("서재 경로를 글자로 적을 수 없습니다")?;
                table(&mut doc, "library")?["root"] = value(s);
            }
            Change::ImportClaudeCode(on) => {
                table(&mut doc, "import")?["claude_code"] = value(*on);
            }
        }
    }
    Ok(doc.to_string())
}

fn table<'a>(doc: &'a mut DocumentMut, name: &str) -> Result<&'a mut toml_edit::Table, String> {
    doc.entry(name)
        .or_insert(Item::Table(toml_edit::Table::new()))
        .as_table_mut()
        .ok_or_else(|| format!("설정의 [{name}]가 표가 아닙니다"))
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

    /// 앱이 고쳐도 사용자가 단 주석과 모르는 값은 그대로 남는다
    #[test]
    fn update_keeps_comments_and_other_values() {
        let raw = "# 내 설정\n[models]\nchat = \"mock/echo\" # 시험\n\n[budget]\nauto_searches_per_day = 3\n[x]\ny = 1\n";
        let models = Models {
            chat: "anthropic/claude-sonnet-5-5".into(),
            ..Models::default()
        };
        let out = apply(
            raw,
            &[
                Change::Models(models.clone()),
                Change::LibraryRoot("/집/여백".into()),
                Change::ImportClaudeCode(true),
            ],
        )
        .unwrap();
        assert!(out.starts_with("# 내 설정\n"), "{out}");
        assert!(out.contains("[x]\ny = 1"), "{out}");
        let c = parse(&out).unwrap();
        assert_eq!(c.models, models);
        assert_eq!(c.budget.auto_searches_per_day, 3);
        assert_eq!(c.library.root, Some(PathBuf::from("/집/여백")));
        assert!(c.import.claude_code);
        assert!(apply("models = 3", &[Change::Models(models)]).is_err());

        let dir = std::env::temp_dir().join(format!("yeobaek-config-{}", std::process::id()));
        let path = dir.join("yeobaek/config.toml");
        let c = update_at(&path, &[Change::ImportClaudeCode(true)]).unwrap();
        assert!(c.import.claude_code);
        assert!(c.library.root.is_none());
        std::fs::remove_dir_all(&dir).unwrap();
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
