//! 첫 실행과 설정 명령: 키, 모델, 글씨, 서재 고르기, 지난 대화 가져오기.

use std::path::PathBuf;
use std::time::Duration;

use tauri::{AppHandle, State};
use yeobaek_brain::proxy::Models;
use yeobaek_library::root::RealProbe;
use yeobaek_library::{Forgotten, Imported, claude_code};

use crate::commands::library::{current_library, spawn_reindex, with_index};
use crate::session::now_ms;
use crate::setup;
use crate::setup::{KeySaved, SetupView};
use crate::state::{AppState, aside, config_path, lock_within};

/// 첫 실행·설정 화면
#[tauri::command]
pub(crate) async fn setup_view(app: AppHandle) -> Result<SetupView, String> {
    aside(app, |state| look(&state)).await
}

/// 색인이 바쁘면(훑거나 가져오는 중) 기다리지 않고 센 수만 비운다. 앱을 켤 때 글을 열기 전에도 부른다
fn look(state: &AppState) -> Result<SetupView, String> {
    let config = state.config()?;
    let index = lock_within(&state.index, Duration::ZERO);
    let counts = index.map(|i| setup::Counts::of(i.as_ref()));
    Ok(SetupView {
        config_error: state.config_error.clone(),
        ..setup::view(&config, state.keys.as_ref(), counts)
    })
}

/// 고를 수 있는 모델 전체(키가 있는 회사의 목록, Claude Code 명령). 회사에 물으므로 따로 돈다
#[tauri::command]
pub(crate) async fn model_choices(app: AppHandle) -> Result<setup::ChoicesView, String> {
    aside(app, move |state| {
        let config = state.config()?;
        let store = state.keys.as_ref();
        let clis = setup::cli_states();
        Ok(setup::choices(
            &config.models,
            store,
            &config.ai,
            |p| setup::list_models(p, store),
            |id, l| setup::link_models(id, l, store),
            &clis,
        ))
    })
    .await
}

/// 키를 키체인에 넣는다. 넣기 전에 그 회사에 한 번 확인한다(몇 초 걸릴 수 있어 따로 돈다).
/// 키는 여기서 키체인으로만 간다. 기록, 설정, 로그에 쓰지 않는다
#[tauri::command]
pub(crate) async fn save_key(
    provider: String,
    key: String,
    app: AppHandle,
) -> Result<KeySaved, String> {
    aside(app, move |state| {
        let saved = setup::save_key(state.keys.as_ref(), &provider, &key, |k| {
            setup::check_key(&provider, k)
        })?;
        drop(key);
        let config = state.config()?;
        state.reconnect(&config);
        Ok(saved)
    })
    .await
}

/// AI 연결(OpenAI 호환 API, CLI 명령)을 더한다. 키는 여기서 키체인으로만 간다
#[tauri::command]
pub(crate) async fn add_ai(
    draft: yeobaek_brain::links::Link,
    key: String,
    app: AppHandle,
) -> Result<setup::Linked, String> {
    aside(app, move |state| {
        let have = state.config()?.ai;
        let (added, config) = setup::add_link(
            &config_path()?,
            &have,
            state.keys.as_ref(),
            &draft,
            &key,
            now_ms(),
        )?;
        state.set_config(config);
        Ok(added)
    })
    .await
}

#[tauri::command]
pub(crate) async fn remove_ai(id: String, app: AppHandle) -> Result<SetupView, String> {
    aside(app, move |state| {
        let now = state.config()?;
        let config = setup::remove_link(&config_path()?, &now, state.keys.as_ref(), &id)?;
        state.set_config(config);
        look(&state)
    })
    .await
}

/// 터미널을 열어 CLI의 설치와 로그인을 시작한다
#[tauri::command]
pub(crate) async fn connect_cli(id: String, app: AppHandle) -> Result<(), String> {
    aside(app, move |_| {
        setup::connect_cli(&id, &yeobaek_brain::config::data_dir()?)
    })
    .await
}

#[tauri::command]
pub(crate) async fn cli_state(
    id: String,
    app: AppHandle,
) -> Result<yeobaek_brain::tools::State, String> {
    aside(app, move |_| setup::cli_state(&id)).await
}

/// 고른 모델이 정말 답하는지 짧은 부탁을 하나 보내 본다
#[tauri::command]
pub(crate) async fn check_ai(model: String, app: AppHandle) -> Result<String, String> {
    aside(app, move |_| setup::check_model(&model)).await
}

/// 키체인에서 키를 지운다
#[tauri::command]
pub(crate) async fn delete_key(provider: String, app: AppHandle) -> Result<SetupView, String> {
    aside(app, move |state| {
        if !yeobaek_brain::keys::PROVIDERS
            .iter()
            .any(|(p, _, _)| *p == provider)
        {
            return Err("키를 넣을 수 없는 회사입니다".into());
        }
        state.keys.delete(&provider).map_err(|e| e.to_string())?;
        let config = state.config()?;
        state.reconnect(&config);
        look(&state)
    })
    .await
}

#[tauri::command]
pub(crate) async fn save_models(models: Models, app: AppHandle) -> Result<SetupView, String> {
    aside(app, move |state| {
        let config = setup::save_models(&config_path()?, models)?;
        state.set_config(config);
        look(&state)
    })
    .await
}

/// 쓰는 화면의 글씨. 화면이 처음 뜰 때 받는다
#[tauri::command]
pub(crate) fn editor_settings(
    state: State<'_, AppState>,
) -> Result<yeobaek_brain::config::Editor, String> {
    Ok(state.config()?.editor)
}

/// 글씨를 저장한다. 저장한 값(맞춘 값)을 돌려준다
#[tauri::command]
pub(crate) fn save_editor(
    editor: yeobaek_brain::config::Editor,
    state: State<'_, AppState>,
) -> Result<yeobaek_brain::config::Editor, String> {
    let config = setup::save_editor(&config_path()?, &editor)?;
    // 글씨만 바뀌었다: 두뇌는 다시 잇지 않는다
    let saved = config.editor.clone();
    state.config.lock().map_err(|e| e.to_string())?.editor = saved.clone();
    Ok(saved)
}

/// 서재를 고른다. 동기화 폴더와 네트워크 드라이브는 까닭을 돌려준다
#[tauri::command]
pub(crate) async fn choose_library(path: PathBuf, app: AppHandle) -> Result<SetupView, String> {
    let handle = app.clone();
    aside(app, move |state| {
        let (lib, config) = setup::choose_library(&config_path()?, &path, &RealProbe)?;
        *state.library.lock().map_err(|e| e.to_string())? = Some(lib);
        state.set_config(config);
        let view = look(&state);
        spawn_reindex(handle);
        view
    })
    .await
}

/// Claude Code 지난 대화를 가져온다(가져오기를 켠다)
#[tauri::command]
pub(crate) async fn import_sessions(app: AppHandle) -> Result<Imported, String> {
    aside(app, move |state| {
        let dir = claude_code::default_dir().ok_or("홈 폴더를 찾지 못했습니다")?;
        // 가져오기는 오래 걸릴 수 있다. 서재 잠금은 바로 놓는다(서재는 경로뿐)
        let lib = current_library(&state).ok_or("서재를 먼저 골라 주세요")?;
        let (r, config) = with_index(&state, |idx| {
            setup::import_sessions(&config_path()?, &lib, idx, &dir, now_ms())
        })?;
        state.set_config(config);
        Ok(r)
    })
    .await
}

/// 지난 대화 가져오기를 끄고, 가져온 것을 색인과 서재의 사본에서 지운다. 원래 기록은 그대로다
#[tauri::command]
pub(crate) async fn forget_sessions(app: AppHandle) -> Result<Forgotten, String> {
    aside(app, move |state| {
        // 먼저 끈다: 앱을 켤 때 뒤에서 도는 가져오기가 지운 뒤에 다시 넣지 않게
        let config = setup::stop_import(&config_path()?)?;
        state.config.lock().map_err(|e| e.to_string())?.import = config.import;
        let lib = current_library(&state);
        let r = with_index(&state, |idx| idx.forget_claude_code(lib.as_ref()))?;
        // 다음 부탁에 붙이려고 찾아 둔 구절도 버린다
        if let Ok(mut g) = state.session.lock()
            && let Some(s) = g.as_mut()
        {
            s.forget_sessions();
        }
        Ok(r)
    })
    .await
}
