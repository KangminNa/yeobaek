//! `yeobaek ask`: 터미널에서 묻고, 차단 함수를 지난 답을 받는다.
//!
//! 글을 주면(`--file 글/<제목>/본문.txt`) 초안, 옆의 `목적.txt`, 고정한 결정을 함께 보낸다.
//! 기록은 글 옆 `.yeobaek/<파일>.db`에, 글이 없으면 앱 데이터 폴더의 `yeobaek/ask.db`에 남긴다.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::json;
use yeobaek_brain::config;
use yeobaek_brain::proxy::{Proxy, UsageSink};
use yeobaek_brain::{AskRequest, ContextPart, Usage};
use yeobaek_core::guard::ItemKind;
use yeobaek_library::{decode, root};
use yeobaek_store::{Spent, Store, UsageRow, kind};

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
    let mut models = config::load()?.models;
    if let Some(m) = args.model {
        models.chat = m;
    }

    let mut req = AskRequest {
        question: args.question,
        ..Default::default()
    };
    let store = match &args.file {
        Some(file) => {
            req.draft = decode::read_text(file)
                .map_err(|e| format!("글을 읽지 못했습니다 ({}): {e}", file.display()))?;
            // 터미널에는 패널이 없다. 글 파일을 직접 줬으니 글 전체가 보인 맥락이다
            req.context.push(ContextPart {
                tag: "draft".into(),
                body: req.draft.clone(),
            });
            req.purpose = read_purpose(file);
            // 글 옆에 기록이 생긴다. 동기화 폴더면 클라우드로 올라간다
            root::check_doc(file, &root::RealProbe).map_err(|at| {
                format!("{at}의 글입니다. 옆에 기록을 남기지 않게, 서재로 복사한 뒤 물어 주세요")
            })?;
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

/// 사용량을 글별 기록에 남긴다. 앱의 대화와 같은 쓰임이다
struct StoreSink<'a> {
    store: &'a Store,
}

impl UsageSink for StoreSink<'_> {
    fn record(&mut self, brain: &str, model: &str, u: &Usage) -> Result<(), String> {
        let spent = Spent {
            job: "chat".into(),
            brain: brain.into(),
            model: model.into(),
            usage: UsageRow {
                input: u.input,
                output: u.output,
                cache_read: u.cache_read,
                searches: u.searches,
            },
            helper: u.helper,
            ..Default::default()
        };
        self.store
            .add_spent(now_ms(), &spent)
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

/// 글 폴더의 `목적.txt`. 없으면 빈 목적(비워둬도 시작된다)
fn read_purpose(file: &Path) -> String {
    let path = file.with_file_name("목적.txt");
    decode::read_text(&path).unwrap_or_default()
}

/// 글 옆 `.yeobaek/<파일>.db`
fn doc_db_path(file: &Path) -> Result<PathBuf, String> {
    let name = file
        .file_name()
        .ok_or_else(|| format!("글 파일 이름이 없습니다: {}", file.display()))?;
    let mut db = name.to_os_string();
    db.push(".db");
    Ok(file.with_file_name(yeobaek_store::RECORD_DIR).join(db))
}

/// 글 없이 물을 때의 기록
fn loose_db_path() -> Result<PathBuf, String> {
    Ok(config::data_dir()?.join("ask.db"))
}

fn open_store(path: &Path) -> Result<Store, String> {
    if let Some(dir) = path.parent() {
        yeobaek_store::make_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    Store::open(path).map_err(|e| format!("기록을 열지 못했습니다 ({}): {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doc_db_sits_next_to_the_draft() {
        let p = doc_db_path(Path::new("/서재/글/첫 글/본문.txt")).unwrap();
        assert_eq!(p, PathBuf::from("/서재/글/첫 글/.yeobaek/본문.txt.db"));
    }
}
