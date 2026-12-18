//! 여백 데스크톱 앱. 화면(ui/)은 편집기와 패널을 그리고, 파일과 기록은 여기(Rust)가 맡는다.
//! 화면에 파일 권한을 주지 않는다: 화면은 열기 대화상자로 경로만 고르고, 읽기·쓰기는 명령으로 부탁한다.

pub mod session;

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tauri::State;
use yeobaek_core::edit::Edit;

use crate::session::{Session, Status};

#[derive(Default)]
struct AppState {
    session: Mutex<Option<Session>>,
}

#[derive(Serialize)]
struct Opened {
    path: String,
    text: String,
}

#[tauri::command]
fn open_doc(path: PathBuf, state: State<'_, AppState>) -> Result<Opened, String> {
    let (session, text) = Session::open(&path)?;
    *state.session.lock().map_err(|e| e.to_string())? = Some(session);
    Ok(Opened {
        path: path.display().to_string(),
        text,
    })
}

#[tauri::command]
fn record_edits(
    edits: Vec<Edit>,
    idle_at: Option<u64>,
    state: State<'_, AppState>,
) -> Result<Status, String> {
    with_session(&state, |s| s.record(&edits, idle_at))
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

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState::default())
        .invoke_handler(tauri::generate_handler![
            open_doc,
            record_edits,
            resync,
            save_doc
        ])
        .run(tauri::generate_context!())
        .expect("여백을 시작하지 못했습니다");
}
