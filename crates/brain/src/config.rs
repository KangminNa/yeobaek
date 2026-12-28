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
//!
//! [editor]                 # 쓰는 화면의 글씨. 내보낼 글꼴과는 따로다
//! font = "sans"            # sans(시스템), serif(명조), mono(고정폭), 또는 글꼴 이름
//! size = 17                # 글자 크기(px, 13~28)
//! line_height = 1.9        # 줄 간격(1.2~2.6)
//! width = 720              # 글 폭(px, 480~1200)
//!
//! [sources.arxiv]          # 자료원(crossref, arxiv). 적지 않으면 켜짐, 하루 200번
//! on = false
//! per_day = 50             # 하루에 찾는 횟수(1~1000)
//!
//! # every_hours = 6       # 새 글을 가져오는 주기(직접 등록한 곳만)
//!
//! [custom.my-1]            # 직접 등록한 자료원(RSS, JSON API). 키는 여기 없다(키체인)
//! name = "나무 소식"
//! kind = "feed"            # feed(RSS·Atom), json
//! url = "https://example.org/rss"   # {q} 자리에 검색어, {key} 자리에 키
//! ```
//!
//! 앱이 이 파일을 고칠 때(첫 실행, 설정)는 바꾼 값만 바꾸고 주석과 다른 값은 그대로 둔다([`update`]).

use std::path::{Path, PathBuf};

use serde::Deserialize;
use toml_edit::{DocumentMut, Item, value};

use crate::Usage;
use crate::custom::{Custom, Kind};
use crate::proxy::Models;
use crate::sources::{Customs, SourceConfig, Sources};

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Config {
    pub models: Models,
    pub budget: Budget,
    pub library: LibraryConfig,
    pub import: ImportConfig,
    pub editor: Editor,
    pub sources: Sources,
    pub custom: Customs,
}

/// 쓰는 화면의 글씨(글꼴, 크기, 줄 간격, 폭). 내보낼 글꼴과는 따로다
#[derive(Debug, Clone, PartialEq, Deserialize, serde::Serialize)]
#[serde(default)]
pub struct Editor {
    /// `sans`, `serif`, `mono`, 또는 글꼴 이름(글자·숫자·띄어쓰기·`-`·`_`만)
    pub font: String,
    pub size: u32,
    pub line_height: f64,
    pub width: u32,
}

impl Default for Editor {
    fn default() -> Self {
        Self {
            font: "sans".into(),
            size: 17,
            line_height: 1.9,
            width: 720,
        }
    }
}

pub const EDITOR_SIZE: (u32, u32) = (13, 28);
pub const EDITOR_LINE_HEIGHT: (f64, f64) = (1.2, 2.6);
pub const EDITOR_WIDTH: (u32, u32) = (480, 1200);
pub const FONT_PRESETS: [&str; 3] = ["sans", "serif", "mono"];

impl Editor {
    /// 쓸 수 있는 값으로: 숫자는 범위 안으로 맞추고(줄 간격은 0.05 단위), 글꼴 이름은 확인한다.
    /// 글꼴 이름은 화면의 CSS 값이 되므로 글자·숫자·띄어쓰기·`-`·`_`만 받는다
    pub fn checked(&self) -> Result<Editor, String> {
        let font = self.font.split_whitespace().collect::<Vec<_>>().join(" ");
        let ok = !font.is_empty()
            && font.chars().count() <= 60
            && font
                .chars()
                .all(|c| c.is_alphanumeric() || c == ' ' || c == '-' || c == '_');
        if !ok {
            return Err(
                "글꼴 이름은 60자 안에서 글자, 숫자, 띄어쓰기, -, _만 쓸 수 있습니다".into(),
            );
        }
        let lh = if self.line_height.is_finite() {
            self.line_height
        } else {
            Editor::default().line_height
        };
        let lh = (lh.clamp(EDITOR_LINE_HEIGHT.0, EDITOR_LINE_HEIGHT.1) * 20.0).round() / 20.0;
        Ok(Editor {
            font,
            size: self.size.clamp(EDITOR_SIZE.0, EDITOR_SIZE.1),
            line_height: lh,
            width: self.width.clamp(EDITOR_WIDTH.0, EDITOR_WIDTH.1),
        })
    }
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
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    Models(Models),
    LibraryRoot(PathBuf),
    ImportClaudeCode(bool),
    /// [`Editor::checked`]를 지난 값만
    Editor(Editor),
    /// 자료원 하나의 설정
    Source(String, SourceConfig),
    /// 직접 등록한 자료원. [`Custom::checked`]를 지난 값만
    AddCustom(String, Custom),
    /// 등록과 그 켜기·횟수 설정을 함께 지운다
    RemoveCustom(String),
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
    // 읽고 고쳐 쓰는 동안 다른 스레드가 끼어들면 한쪽이 바꾼 값이 사라진다
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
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
            Change::Editor(e) => {
                let t = table(&mut doc, "editor")?;
                t["font"] = value(&e.font);
                t["size"] = value(i64::from(e.size));
                t["line_height"] = value(e.line_height);
                t["width"] = value(i64::from(e.width));
            }
            Change::AddCustom(id, c) => {
                let all = table(&mut doc, "custom")?;
                if all.is_empty() {
                    all.set_implicit(true);
                }
                let mut t = toml_edit::Table::new();
                t["name"] = value(&c.name);
                t["kind"] = value(match c.kind {
                    Kind::Feed => "feed",
                    Kind::Json => "json",
                });
                t["url"] = value(&c.url);
                if let Some(h) = &c.header {
                    t["header"] = value(h);
                }
                if c.kind == Kind::Json {
                    let mut m = toml_edit::InlineTable::new();
                    m.insert("list", c.map.list.as_str().into());
                    m.insert("title", c.map.title.as_str().into());
                    m.insert("link", c.map.link.as_str().into());
                    m.insert("text", toml_edit::Array::from_iter(&c.map.text).into());
                    t["map"] = value(m);
                }
                all[id] = Item::Table(t);
            }
            Change::RemoveCustom(id) => {
                for name in ["custom", "sources"] {
                    if let Some(t) = doc.get_mut(name).and_then(Item::as_table_like_mut) {
                        t.remove(id);
                    }
                }
            }
            Change::Source(id, c) => {
                let all = table(&mut doc, "sources")?;
                if all.is_empty() {
                    all.set_implicit(true);
                }
                let t = all
                    .entry(id)
                    .or_insert(Item::Table(toml_edit::Table::new()))
                    .as_table_like_mut()
                    .ok_or_else(|| format!("설정의 [sources.{id}]가 표가 아닙니다"))?;
                t.insert("on", value(c.on));
                t.insert("per_day", value(i64::from(c.per_day)));
                if c.every_hours > 0 {
                    t.insert("every_hours", value(i64::from(c.every_hours)));
                } else {
                    t.remove("every_hours");
                }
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

    /// 여러 스레드가 한꺼번에 고쳐도 서로의 값을 지우지 않는다
    #[test]
    fn changes_from_many_threads_are_all_kept() {
        let dir = std::env::temp_dir().join(format!("yeobaek-config-many-{}", std::process::id()));
        let path = dir.join("config.toml");
        for i in 0..20 {
            let _ = std::fs::remove_file(&path);
            let root = format!("/서재/{i}");
            let models = Models {
                chat: format!("mock/{i}"),
                ..Models::default()
            };
            std::thread::scope(|t| {
                t.spawn(|| update_at(&path, &[Change::Models(models)]).unwrap());
                t.spawn(|| update_at(&path, &[Change::ImportClaudeCode(true)]).unwrap());
                t.spawn(|| update_at(&path, &[Change::LibraryRoot(root.clone().into())]).unwrap());
            });
            let raw = std::fs::read_to_string(&path).unwrap();
            for want in [format!("mock/{i}"), "claude_code = true".into(), root] {
                assert!(raw.contains(&want), "{want}: {raw}");
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// 글씨: 범위 밖 값은 맞추고, CSS가 될 수 없는 글꼴 이름은 받지 않는다. 파일에는 그 값만 바뀐다
    #[test]
    fn editor_values_are_checked_and_saved() {
        assert_eq!(parse("").unwrap().editor, Editor::default());
        let e = Editor {
            font: "  Noto   Serif KR ".into(),
            size: 99,
            line_height: 0.4,
            width: 3,
        }
        .checked()
        .unwrap();
        assert_eq!(
            (e.font.as_str(), e.size, e.line_height, e.width),
            ("Noto Serif KR", 28, 1.2, 480)
        );
        let e = Editor {
            line_height: 1.83,
            ..Editor::default()
        }
        .checked()
        .unwrap();
        assert_eq!(e.line_height, 1.85);
        for bad in [
            "",
            "a; color: red",
            "x\"y",
            "url(a)",
            "가{}",
            &"가".repeat(61),
        ] {
            let e = Editor {
                font: bad.to_string(),
                ..Editor::default()
            };
            assert!(e.checked().is_err(), "{bad}");
        }
        let nan = Editor {
            line_height: f64::NAN,
            ..Editor::default()
        };
        assert_eq!(nan.checked().unwrap().line_height, 1.9);

        let raw = "# 내 설정\n[editor]\nfont = \"serif\" # 명조\n";
        let out = apply(
            raw,
            &[Change::Editor(Editor {
                size: 20,
                ..Editor::default()
            })],
        )
        .unwrap();
        assert!(out.starts_with("# 내 설정\n"), "{out}");
        let c = parse(&out).unwrap();
        assert_eq!((c.editor.font.as_str(), c.editor.size), ("sans", 20));
        assert_eq!(c.editor.line_height, 1.9);
    }

    #[test]
    fn sources_are_changed_one_at_a_time() {
        assert!(parse("").unwrap().sources.is_empty());
        let c = SourceConfig {
            on: false,
            per_day: 50,
            every_hours: 6,
        };
        let out = apply("# 내 설정\n", &[Change::Source("arxiv".into(), c)]).unwrap();
        assert!(out.contains("# 내 설정"), "{out}");
        assert!(out.contains("[sources.arxiv]\non = false"), "{out}");
        assert!(!out.contains("[sources]\n"), "{out}");
        let out = apply(
            &out,
            &[Change::Source("crossref".into(), SourceConfig::default())],
        )
        .unwrap();
        let s = parse(&out).unwrap().sources;
        assert_eq!((s["arxiv"], s["crossref"]), (c, SourceConfig::default()));
    }

    #[test]
    fn custom_sources_are_added_and_removed() {
        let c = Custom {
            name: "인구 \"통계\"".into(),
            kind: Kind::Json,
            url: "https://a.kr/s?k={key}&q={q}".into(),
            header: None,
            map: crate::custom::Map {
                list: "a.b".into(),
                title: "t".into(),
                link: String::new(),
                text: vec!["x".into(), "y".into()],
            },
        };
        let on = SourceConfig::default();
        let raw = "# 내 설정\n[sources.arxiv]\non = false\n";
        let out = apply(
            raw,
            &[
                Change::AddCustom("my-1".into(), c.clone()),
                Change::Source("my-1".into(), on),
            ],
        )
        .unwrap();
        let p = parse(&out).unwrap();
        assert_eq!(p.custom["my-1"], c, "{out}");
        assert!(p.sources.contains_key("my-1"));
        let out = apply(&out, &[Change::RemoveCustom("my-1".into())]).unwrap();
        let p = parse(&out).unwrap();
        assert!(
            p.custom.is_empty() && !p.sources.contains_key("my-1"),
            "{out}"
        );
        assert!(!p.sources["arxiv"].on && out.starts_with("# 내 설정"));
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
