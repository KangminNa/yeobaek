//! 여백 데스크톱 앱. 화면(ui/)은 편집기와 패널을 그리고, 파일과 기록은 여기(Rust)가 맡는다.
//! 화면에 파일 권한을 주지 않는다: 화면은 열기 대화상자로 경로만 고르고, 읽기·쓰기는 명령으로 부탁한다.

pub mod collect;
pub mod session;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};
use yeobaek_brain::config;
use yeobaek_core::card::Card;
use yeobaek_core::edit::Edit;
use yeobaek_core::now::Now;
use yeobaek_core::purpose::PurposeKind;

use crate::collect::Collector;
use crate::session::{Clock, Pending, PurposeView, Session, Status, now_ms};

struct AppState {
    session: Mutex<Option<Session>>,
    /// 실행할 때 준 글 경로(`yeobaek-app 본문.txt`). 화면이 처음 뜰 때 연다
    initial: Option<PathBuf>,
    collector: Arc<Collector>,
}

/// 수집이 끝났다는 알림. 화면은 입력이 멈춰 있을 때만 "모은 것"을 다시 그린다
#[derive(Clone, Serialize)]
struct CollectedNote {
    added: usize,
    /// 사용자가 알아야 할 실패(연결 끊김 등). 출처가 확인되지 않아 버린 카드는 여기 오지 않는다
    error: Option<String>,
}

#[tauri::command]
fn initial_path(state: State<'_, AppState>) -> Option<String> {
    state.initial.as_ref().map(|p| p.display().to_string())
}

#[derive(Serialize)]
struct Opened {
    path: String,
    text: String,
    purpose: PurposeView,
    now: Now,
    cards: Vec<Card>,
}

#[derive(Serialize)]
struct PurposeSaved {
    purpose: PurposeView,
    status: Status,
}

/// 지금 시각과, 사용자 시간대로 오늘 0시. 한국에서 UTC를 쓰면 오전 9시에 "오늘"이 바뀐다
fn clock() -> Clock {
    let now = now_ms();
    let day_start_ms = jiff::Zoned::now()
        .start_of_day()
        .map(|z| z.timestamp().as_millisecond().max(0) as u64)
        .unwrap_or(now);
    Clock {
        now_ms: now,
        day_start_ms,
    }
}

#[tauri::command]
fn open_doc(path: PathBuf, state: State<'_, AppState>) -> Result<Opened, String> {
    let (session, text) = Session::open(&path)?;
    let opened = Opened {
        path: path.display().to_string(),
        text,
        purpose: session.purpose_view()?,
        now: session.now(clock())?,
        cards: session.cards()?,
    };
    *state.session.lock().map_err(|e| e.to_string())? = Some(session);
    Ok(opened)
}

/// 편집을 기록한다. `idle`이면 입력이 멈춘 것이고, 그때만 "지금"을 돌려준다.
/// 멈췄고 보낼 때가 되었으면 차면 보내기를 뒤에서 시작한다
#[tauri::command]
fn record_edits(
    edits: Vec<Edit>,
    idle: bool,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Status, String> {
    let c = clock();
    let (status, pending) = with_session(&state, |s| {
        let mut status = s.record(&edits, idle.then_some(c))?;
        let pending = if idle {
            s.take_collect(c, state.collector.hold(&today()))?
        } else {
            None
        };
        if pending.is_some() {
            // 방금 보냈으니 "다음 수집"은 비운 무게와 대기 시간으로 다시 센다
            status.weight = 0.0;
            status.now = Some(s.now(c)?);
        }
        Ok((status, pending))
    })?;
    if let Some(p) = pending {
        spawn_collect(app, state.collector.clone(), p);
    }
    Ok(status)
}

/// 잠금 밖에서 두뇌를 부르고, 끝나면 세션을 다시 잠가 카드를 쌓는다
fn spawn_collect(app: AppHandle, collector: Arc<Collector>, p: Pending) {
    if !collector.start() {
        return;
    }
    std::thread::spawn(move || {
        let result = collector.run(&p, &today());
        let state = app.state::<AppState>();
        let added = state.session.lock().ok().and_then(|mut guard| {
            let s = guard.as_mut().filter(|s| s.path() == p.path)?;
            s.add_gathered(&p, &result, now_ms())
                .inspect_err(|e| eprintln!("{e}"))
                .ok()
        });
        collector.finish();
        let error = match &result {
            Err(e) => Some(format!("자동 수집: {e}")),
            Ok(_) => None,
        };
        let _ = app.emit(
            "collected",
            CollectedNote {
                added: added.unwrap_or(0),
                error,
            },
        );
    });
}

#[tauri::command]
fn list_cards(state: State<'_, AppState>) -> Result<Vec<Card>, String> {
    with_session(&state, |s| s.cards())
}

/// 사용자 시간대의 오늘(하루 한도를 세는 날)
fn today() -> String {
    jiff::Zoned::now().date().to_string()
}

#[tauri::command]
fn save_purpose(
    kind: PurposeKind,
    fields: Vec<(String, String)>,
    state: State<'_, AppState>,
) -> Result<PurposeSaved, String> {
    with_session(&state, |s| {
        let (purpose, status) = s.save_purpose(kind, &fields, clock())?;
        Ok(PurposeSaved { purpose, status })
    })
}

#[tauri::command]
fn resync(text: String, state: State<'_, AppState>) -> Result<Status, String> {
    with_session(&state, |s| Ok(s.resync(&text)))
}

#[tauri::command]
fn save_doc(text: String, state: State<'_, AppState>) -> Result<Status, String> {
    with_session(&state, |s| s.save(&text, now_ms()))
}

fn with_session<T>(
    state: &State<'_, AppState>,
    f: impl FnOnce(&mut Session) -> Result<T, String>,
) -> Result<T, String> {
    let mut guard = state.session.lock().map_err(|e| e.to_string())?;
    let session = guard.as_mut().ok_or("열린 글이 없습니다")?;
    f(session)
}

pub fn run() {
    let (config, config_error) = match config::load() {
        Ok(c) => (c, None),
        Err(e) => (config::Config::default(), Some(e)),
    };
    if let Some(e) = &config_error {
        eprintln!("설정을 읽지 못해 기본값을 씁니다: {e}");
    }
    let usage_db = config::data_dir().ok().map(|d| d.join("auto-usage.db"));
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState {
            session: Mutex::new(None),
            initial: std::env::args_os().nth(1).map(PathBuf::from),
            collector: Arc::new(Collector::new(config, usage_db.as_deref())),
        })
        .invoke_handler(tauri::generate_handler![
            open_doc,
            record_edits,
            resync,
            save_doc,
            save_purpose,
            list_cards,
            initial_path
        ])
        .run(tauri::generate_context!())
        .expect("여백을 시작하지 못했습니다");
}
