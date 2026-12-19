//! 여백 데스크톱 앱. 화면(ui/)은 편집기와 패널을 그리고, 파일과 기록은 여기(Rust)가 맡는다.
//! 화면에 파일 권한을 주지 않는다: 화면은 열기 대화상자로 경로만 고르고, 읽기·쓰기는 명령으로 부탁한다.

pub mod session;

use std::path::PathBuf;
use std::sync::Mutex;

use serde::Serialize;
use tauri::State;
use yeobaek_core::edit::Edit;
use yeobaek_core::now::Now;
use yeobaek_core::purpose::PurposeKind;

use crate::session::{Clock, PurposeView, Session, Status, now_ms};

#[derive(Default)]
struct AppState {
    session: Mutex<Option<Session>>,
    /// 실행할 때 준 글 경로(`yeobaek-app 본문.txt`). 화면이 처음 뜰 때 연다
    initial: Option<PathBuf>,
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
    };
    *state.session.lock().map_err(|e| e.to_string())? = Some(session);
    Ok(opened)
}

/// 편집을 기록한다. `idle`이면 입력이 멈춘 것이고, 그때만 "지금"을 돌려준다
#[tauri::command]
fn record_edits(
    edits: Vec<Edit>,
    idle: bool,
    state: State<'_, AppState>,
) -> Result<Status, String> {
    with_session(&state, |s| s.record(&edits, idle.then(clock)))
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
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState {
            initial: std::env::args_os().nth(1).map(PathBuf::from),
            ..Default::default()
        })
        .invoke_handler(tauri::generate_handler![
            open_doc,
            record_edits,
            resync,
            save_doc,
            save_purpose,
            initial_path
        ])
        .run(tauri::generate_context!())
        .expect("여백을 시작하지 못했습니다");
}
