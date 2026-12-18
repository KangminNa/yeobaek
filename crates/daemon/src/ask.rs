//! `yeobaek ask`: 터미널에서 묻고, 차단 함수를 지난 답을 받는다.
//!
//! 글을 주면(`--file 글/<제목>/본문.txt`) 초안, 옆의 `목적.txt`, 고정한 결정을 함께 보낸다.
//! 기록은 글 옆 `.yeobaek/<파일>.db`에, 글이 없으면 앱 데이터 폴더의 `yeobaek/ask.db`에 남긴다.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use serde_json::json;
use yeobaek_brain::proxy::{Models, Proxy, UsageSink};
use yeobaek_brain::{AskRequest, Usage};
use yeobaek_core::guard::ItemKind;
use yeobaek_store::{Store, UsageRow, kind};

/// 설정 파일. 비밀 정보는 없다
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Config {
    models: Models,
}

pub struct Args {
    pub question: String,
    pub file: Option<PathBuf>,
    pub model: Option<String>,
}

pub fn run(args: Args) -> ExitCode {
    match ask(args) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn ask(args: Args) -> Result<ExitCode, String> {
    let mut models = load_config()?.models;
    if let Some(m) = args.model {
        models.chat = m;
    }

    let mut req = AskRequest {
        question: args.question,
        ..Default::default()
    };
    let store = match &args.file {
        Some(file) => {
            req.draft = std::fs::read_to_string(file)
                .map_err(|e| format!("글을 읽지 못했습니다 ({}): {e}", file.display()))?;
            req.purpose = read_purpose(file);
            let store = open_store(&doc_db_path(file)?)?;
            req.pins = store.pins().map_err(|e| e.to_string())?;
            store
        }
        None => open_store(&loose_db_path()?)?,
    };

    // 모델 이름까지 정한 뒤에 연결한다. 연결이 실패하면 다른 모델로 바꾸지 않고 멈춘다
    let mut proxy = Proxy::connect(&models).map_err(|e| e.to_string())?;
    let brain = proxy.brain(yeobaek_brain::proxy::Role::Chat);
    let who = format!("{}/{}", brain.name(), brain.model());

    append(
        &store,
        kind::ASK,
        json!({ "question": req.question, "model": who, "file": args.file }),
    )?;

    let mut sink = StoreSink { store: &store };
    let routed = proxy.ask(&req, &mut sink).map_err(|e| e.to_string())?;
    let verdict = &routed.answer.verdict;

    append(
        &store,
        kind::ANSWER,
        json!({ "model": who, "items": verdict.kept }),
    )?;
    for (item, reason) in &verdict.blocked {
        append(
            &store,
            kind::BLOCKED,
            json!({ "model": who, "item": item, "why": reason }),
        )?;
    }

    for item in &verdict.kept {
        println!("[{}] {}", label(item.kind), item.text);
    }
    if verdict.kept.is_empty() {
        println!("(보여줄 항목이 없습니다)");
    }
    if !verdict.blocked.is_empty() {
        println!(
            "\n막은 항목 {}개: 초안을 되풀이하거나 너무 길었습니다",
            verdict.blocked.len()
        );
    }
    let u = routed.answer.usage;
    eprintln!(
        "\n{who} · 입력 {} · 출력 {} · 캐시 {}",
        u.input, u.output, u.cache_read
    );
    Ok(ExitCode::SUCCESS)
}

/// 사용량을 글별 기록의 usage 표에 남긴다. 날짜는 사용자 시간대 기준
struct StoreSink<'a> {
    store: &'a Store,
}

impl UsageSink for StoreSink<'_> {
    fn record(&mut self, brain: &str, model: &str, u: &Usage) -> Result<(), String> {
        let row = UsageRow {
            input: u.input,
            output: u.output,
            cache_read: u.cache_read,
            searches: u.searches,
        };
        self.store
            .add_usage(&today(), brain, model, &row)
            .map_err(|e| e.to_string())
    }
}

fn label(k: ItemKind) -> &'static str {
    match k {
        ItemKind::Evidence => "근거",
        ItemKind::Counter => "반론",
        ItemKind::Structure => "구조",
        ItemKind::Gap => "빈틈",
        ItemKind::Info => "정보",
        ItemKind::Check => "확인",
    }
}

fn append(store: &Store, kind: &str, data: serde_json::Value) -> Result<(), String> {
    store
        .append_event(now_ms(), kind, &data.to_string())
        .map(|_| ())
        .map_err(|e| format!("기록하지 못했습니다: {e}"))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn today() -> String {
    jiff::Zoned::now().date().to_string()
}

/// 글 폴더의 `목적.txt`. 없으면 빈 목적(비워둬도 시작된다)
fn read_purpose(file: &Path) -> String {
    let path = file.with_file_name("목적.txt");
    std::fs::read_to_string(path).unwrap_or_default()
}

/// 글 옆 `.yeobaek/<파일>.db`
fn doc_db_path(file: &Path) -> Result<PathBuf, String> {
    let name = file
        .file_name()
        .ok_or_else(|| format!("글 파일 이름이 없습니다: {}", file.display()))?;
    let mut db = name.to_os_string();
    db.push(".db");
    Ok(file.with_file_name(".yeobaek").join(db))
}

/// 글 없이 물을 때의 기록
fn loose_db_path() -> Result<PathBuf, String> {
    dirs::data_dir()
        .map(|d| d.join("yeobaek").join("ask.db"))
        .ok_or_else(|| "앱 데이터 폴더를 찾지 못했습니다".to_string())
}

fn open_store(path: &Path) -> Result<Store, String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    Store::open(path).map_err(|e| format!("기록을 열지 못했습니다 ({}): {e}", path.display()))
}

/// `~/.config/yeobaek/config.toml`. 없으면 기본값
fn load_config() -> Result<Config, String> {
    let Some(path) = config_path() else {
        return Ok(Config::default());
    };
    match std::fs::read_to_string(&path) {
        Ok(raw) => toml::from_str(&raw).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

fn config_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|h| h.join(".config")))?;
    Some(base.join("yeobaek").join("config.toml"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doc_db_sits_next_to_the_draft() {
        let p = doc_db_path(Path::new("/서재/글/첫 글/본문.txt")).unwrap();
        assert_eq!(p, PathBuf::from("/서재/글/첫 글/.yeobaek/본문.txt.db"));
    }

    #[test]
    fn config_models_default_and_override() {
        let c: Config = toml::from_str("").unwrap();
        assert_eq!(c.models.chat, yeobaek_brain::proxy::DEFAULT_MODEL);
        let c: Config = toml::from_str("[models]\nchat = \"mock/echo\"\n").unwrap();
        assert_eq!(c.models.chat, "mock/echo");
        assert_eq!(c.models.auto, yeobaek_brain::proxy::DEFAULT_MODEL);
    }
}
