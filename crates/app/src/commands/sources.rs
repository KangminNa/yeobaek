//! 자료원 명령: 보기, 말로 바꾸기, 저장, 등록, 지우기, 확인.

use std::sync::{Mutex, MutexGuard};

use tauri::AppHandle;
use yeobaek_brain::config::Config;

use crate::commands::auto::poll_feeds;
use crate::sources;
use crate::state::{AppState, aside, config_path};

/// 자료원 화면
#[tauri::command]
pub(crate) async fn sources_view(app: AppHandle) -> Result<Vec<sources::SourceView>, String> {
    aside(app, move |state| source_views(&state)).await
}

fn source_views(state: &AppState) -> Result<Vec<sources::SourceView>, String> {
    let mut all = sources::view(&yeobaek_brain::sources::shared())?;
    for v in all.iter_mut().filter(|v| v.watchable) {
        v.waiting = state.feeds.waiting(&v.id);
    }
    Ok(all)
}

/// 말로 바꾸기: 대화 모델이 말을 바꿀 내용으로 옮긴다. 여기서는 아무것도 바꾸지 않는다.
/// 적용은 사용자가 누를 때 `save_source`, `add_source`, `remove_source`로만 한다
#[tauri::command]
pub(crate) async fn plan_sources(ask: String, app: AppHandle) -> Result<sources::PlanView, String> {
    aside(app, move |state| {
        if yeobaek_library::redact::scrub(&ask).1 > 0 {
            return Err("키나 비밀번호처럼 보이는 글이 있어 보내지 않았습니다".into());
        }
        let known = sources::known(&yeobaek_brain::sources::shared())?;
        let req = yeobaek_brain::manage::ManageRequest::new(&ask, known)?;
        let routed = state.chat.manage(&req).map_err(|e| e.to_string())?;
        Ok(sources::PlanView {
            plan: routed.answer,
            model: routed.model,
        })
    })
    .await
}

/// 자료원을 바꾸는 일은 하나씩 한다. 잇달아 눌러도 앞의 것이 뒤의 것을 덮지 않게
fn in_turn() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(|e| e.into_inner())
}

/// 자료원 하나를 켜고 끄거나 하루 횟수를 바꾼다. 바로 듣는다(두뇌를 다시 잇지 않는다)
#[tauri::command]
pub(crate) async fn save_source(
    id: String,
    on: bool,
    per_day: u32,
    every_hours: u32,
    app: AppHandle,
) -> Result<Vec<sources::SourceView>, String> {
    let handle = app.clone();
    aside(app, move |state| {
        let _turn = in_turn();
        let shared = yeobaek_brain::sources::shared();
        let config = sources::save(
            &config_path()?,
            &shared,
            &id,
            yeobaek_brain::sources::SourceConfig {
                on,
                per_day,
                every_hours,
            },
        )?;
        keep_sources(&state, config)?;
        if shared.config(&id).every_hours == 0 {
            state.feeds.forget(&id)?;
        } else {
            // 기준이 될 첫 목록을 바로 받아 둔다(그 뒤에 올라온 글이 새 글이 되게)
            std::thread::spawn(move || poll_feeds(&handle));
        }
        source_views(&state)
    })
    .await
}

/// 등록하기 전에 불러와 본다. 키는 이 요청에만 쓰고 남기지 않는다
#[tauri::command]
pub(crate) async fn inspect_source(
    draft: yeobaek_brain::custom::Custom,
    key: String,
    query: String,
) -> Result<yeobaek_brain::custom::Inspection, String> {
    tauri::async_runtime::spawn_blocking(move || sources::inspect(&draft, &key, &query))
        .await
        .map_err(|e| e.to_string())?
}

/// 자료원을 등록한다. 키는 여기서 키체인으로만 간다
#[tauri::command]
pub(crate) async fn add_source(
    draft: yeobaek_brain::custom::Custom,
    key: String,
    app: AppHandle,
) -> Result<Vec<sources::SourceView>, String> {
    aside(app, move |state| {
        let _turn = in_turn();
        let shared = yeobaek_brain::sources::shared();
        let config = sources::add(&config_path()?, &shared, state.keys.as_ref(), &draft, &key)?;
        keep_sources(&state, config)?;
        source_views(&state)
    })
    .await
}

/// 등록한 자료원과 그 키를 지운다
#[tauri::command]
pub(crate) async fn remove_source(
    id: String,
    app: AppHandle,
) -> Result<Vec<sources::SourceView>, String> {
    aside(app, move |state| {
        let _turn = in_turn();
        let shared = yeobaek_brain::sources::shared();
        let config = sources::remove(&config_path()?, &shared, state.keys.as_ref(), &id)?;
        keep_sources(&state, config)?;
        state.feeds.forget(&id)?;
        source_views(&state)
    })
    .await
}

fn keep_sources(state: &AppState, config: Config) -> Result<(), String> {
    let mut c = state.config.lock().map_err(|e| e.to_string())?;
    c.sources = config.sources;
    c.custom = config.custom;
    Ok(())
}

/// 자료원에 한 번 물어 연결을 확인한다. 결과는 "마지막 결과"로 보인다
#[tauri::command]
pub(crate) async fn check_source(
    id: String,
    app: AppHandle,
) -> Result<Vec<sources::SourceView>, String> {
    aside(app, move |state| {
        let shared = yeobaek_brain::sources::shared();
        shared.allow(&id, yeobaek_brain::sources::Call::Lookup)?;
        use yeobaek_brain::sources::{ARXIV, CROSSREF};
        if [ARXIV, CROSSREF].contains(&id.as_str()) {
            yeobaek_brain::scholar::probe(&id)?;
        } else {
            yeobaek_brain::reference::probe(&id)?;
        }
        source_views(&state)
    })
    .await
}
