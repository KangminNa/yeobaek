//! 여백 데스크톱 앱. 화면(ui/)은 편집기와 패널을 그리고, 파일과 기록은 여기(Rust)가 맡는다.
//! 화면에 파일 권한을 주지 않는다: 화면은 열기 대화상자로 경로만 고르고, 읽기·쓰기는 명령으로 부탁한다.

pub mod block;
pub mod collect;
pub mod convert;
pub mod feeds;
mod library;
pub mod predict;
pub mod reading;
pub mod review;
pub mod session;
pub mod setup;
pub mod sources;
pub mod suggest;
pub mod talk;
pub mod write;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WindowEvent};
use yeobaek_brain::config::{self, Config};
use yeobaek_brain::keys::{KeyStore, OsKeychain};
use yeobaek_brain::proxy::{Models, NoUsage, Proxy, Role, Routed};
use yeobaek_brain::scholar::Checker;
use yeobaek_brain::{AskRequest, BrainError, Made, MakeRequest};
use yeobaek_core::card::Card;
use yeobaek_core::edit::Edit;
use yeobaek_core::now::Now;
use yeobaek_core::purpose::PurposeKind;
use yeobaek_library::root::RealProbe;
use yeobaek_library::search::{Added, Hit, Reindexed};
use yeobaek_library::{Imported, Index, Library, claude_code};

use crate::block::BlockView;
use crate::collect::Collector;
use crate::predict::PredictView;
use crate::review::{PendingReview, ReviewView};
use crate::session::{Clock, Pending, PurposeView, Session, Status, now_ms};
use crate::setup::{KeySaved, SetupView};
use crate::talk::{ChatView, ContextItem, Turn};
use crate::write::{MakeAsk, Preview};

const FEED_TICK: std::time::Duration = std::time::Duration::from_secs(60);

struct AppState {
    session: Mutex<Option<Session>>,
    /// 실행할 때 준 글 경로(`yeobaek-app 본문.txt`). 화면이 처음 뜰 때 연다
    initial: Option<PathBuf>,
    collector: Arc<Collector>,
    feeds: feeds::Feeds,
    chat: Lane,
    writer: Lane,
    /// 지금 설정(첫 실행·설정 화면에서 바뀐다)
    config: Mutex<Config>,
    keys: Arc<dyn KeyStore>,
    /// 고른 서재. 첫 실행 전에는 없다
    library: Mutex<Option<Library>>,
    /// 서재 색인(앱 데이터 폴더). 처음 쓸 때 연다
    index: Mutex<Option<Index>>,
    /// 뒤에서 서재를 훑는 중(겹쳐 돌지 않게)
    reindexing: AtomicBool,
    /// 닫기: 화면이 저장을 마쳤으니 정말 닫아도 된다
    may_exit: AtomicBool,
    /// 닫기를 화면에 물은 중이다(몇 번째 물음인가, 0이면 묻지 않는 중)
    closing: AtomicU64,
    /// 화면이 닫기 물음을 받았다(살아 있다). 받지 않으면 앱이 대신 저장한다
    close_acked: AtomicBool,
    /// 검토 보기를 켰다(앱 전체. 다른 글을 열어도 그대로)
    reviewing: AtomicBool,
    /// 멈추면 저절로 쓸거리를 추천한다. 화면이 알려 줄 때까지는 꺼져 있다
    suggesting: AtomicBool,
}

impl AppState {
    /// 모델이나 키가 바뀌었다: 모든 두뇌 연결을 버린다(다음 부를 때 새로 연결)
    fn reconnect(&self, config: &Config) {
        self.chat.reconfigure(&config.models);
        self.writer.reconfigure(&config.models);
        self.collector.reconfigure(config.clone());
    }

    fn set_config(&self, config: Config) {
        self.reconnect(&config);
        if let Ok(mut c) = self.config.lock() {
            *c = config;
        }
    }
}

/// 역할 하나의 두뇌(대화, 써줘). 역할마다 따로 둔다(수집이나 써줘가 오래 걸려도 대화는 기다리지 않게).
/// 처음 부를 때 연결한다. 사용량은 답과 함께 글별 기록에 남기므로(`finish_ask`, `finish_make`) 여기서는 버린다
struct Lane {
    role: Role,
    models: Mutex<Models>,
    proxy: Mutex<Option<Proxy>>,
}

impl Lane {
    fn new(role: Role, models: &Models) -> Self {
        Self {
            role,
            models: Mutex::new(models.clone()),
            proxy: Mutex::new(None),
        }
    }

    fn reconfigure(&self, models: &Models) {
        if let Ok(mut m) = self.models.lock() {
            *m = models.clone();
        }
        if let Ok(mut p) = self.proxy.lock() {
            *p = None;
        }
    }

    fn models(&self) -> Result<Models, BrainError> {
        self.models
            .lock()
            .map(|m| m.clone())
            .map_err(|e| BrainError::Unavailable(e.to_string()))
    }

    fn with<T>(
        &self,
        f: impl FnOnce(&mut Proxy) -> Result<T, BrainError>,
    ) -> Result<T, BrainError> {
        let mut guard = self
            .proxy
            .lock()
            .map_err(|e| BrainError::Unavailable(e.to_string()))?;
        if guard.is_none() {
            *guard = Some(Proxy::connect_role(&self.models()?, self.role)?);
        }
        f(guard.as_mut().expect("방금 넣었다"))
    }

    fn ask(&self, req: &AskRequest) -> Result<Routed, BrainError> {
        self.with(|p| p.ask(req, &mut NoUsage))
    }

    /// 글만 읽기(11-2). 대화 두뇌로 본문만 보낸다
    fn read(
        &self,
        req: &yeobaek_brain::reading::ReadRequest,
    ) -> Result<Routed<yeobaek_brain::reading::Reading>, BrainError> {
        self.with(|p| p.read(req, &mut NoUsage))
    }

    /// 쓸거리 추천(사용자가 눌렀을 때)
    fn suggest(
        &self,
        req: &yeobaek_brain::suggest::SuggestRequest,
    ) -> Result<Routed<yeobaek_brain::suggest::Suggestions>, BrainError> {
        self.with(|p| p.suggest(req, false, &mut NoUsage))
    }

    /// 말로 자료원 관리. 제안만 받는다
    fn manage(
        &self,
        req: &yeobaek_brain::manage::ManageRequest,
    ) -> Result<Routed<yeobaek_brain::manage::Plan>, BrainError> {
        self.with(|p| p.manage(req, &mut NoUsage))
    }

    /// 찾아 쓰기의 출처는 링크를 열어 구절을 확인한다. 시험 두뇌(`mock/`)일 때만 이 컴퓨터 안쪽 주소를 연다
    fn make(&self, req: &MakeRequest) -> Result<Routed<Made>, BrainError> {
        let check = Checker::standard(self.models()?.make.starts_with("mock/"))?;
        self.with(|p| p.make(req, &check, &mut NoUsage))
    }

    /// 블록은 찾지 않는다. 근거 확인은 프록시 안([`yeobaek_brain::block::check`])에서 한다
    fn block(
        &self,
        req: &yeobaek_brain::block::BlockRequest,
    ) -> Result<Routed<yeobaek_brain::block::Checked>, BrainError> {
        self.with(|p| p.block(req, &mut NoUsage))
    }
}

/// 수집이 끝났다는 알림. 화면은 입력이 멈춰 있을 때만 "모은 것"을 다시 그린다
#[derive(Clone, Serialize)]
struct CollectedNote {
    added: usize,
    /// 사용자가 알아야 할 실패(연결 끊김 등). 출처가 확인되지 않아 버린 카드는 여기 오지 않는다
    error: Option<String>,
}

/// 처음 열 글: 실행할 때 준 경로, 없으면 서재에서 가장 최근에 고친 글
#[tauri::command]
fn initial_path(state: State<'_, AppState>) -> Option<String> {
    if let Some(p) = &state.initial {
        return Some(p.display().to_string());
    }
    let lib = state.library.lock().ok()?;
    lib.as_ref()?
        .docs()
        .into_iter()
        .next()
        .map(|p| p.display().to_string())
}

fn config_path() -> Result<PathBuf, String> {
    config::path().ok_or_else(|| "설정 폴더를 찾지 못했습니다".to_string())
}

/// 색인을 (처음이면 열어서) 빌린다
fn with_index<T>(
    state: &AppState,
    f: impl FnOnce(&mut Index) -> Result<T, String>,
) -> Result<T, String> {
    let mut guard = state.index.lock().map_err(|e| e.to_string())?;
    if guard.is_none() {
        let path = setup::index_path()?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        *guard = Some(Index::open(&path).map_err(|e| format!("서재 색인을 열지 못했습니다: {e}"))?);
    }
    f(guard.as_mut().expect("방금 넣었다"))
}

/// 첫 실행·설정 화면
#[tauri::command]
fn setup_view(state: State<'_, AppState>) -> Result<SetupView, String> {
    let config = state.config.lock().map_err(|e| e.to_string())?.clone();
    let index = state.index.lock().map_err(|e| e.to_string())?;
    Ok(setup::view(&config, state.keys.as_ref(), index.as_ref()))
}

/// 고를 수 있는 모델 전체(키가 있는 회사의 목록, Claude Code 명령). 회사에 물으므로 따로 돈다
#[tauri::command]
async fn model_choices(app: AppHandle) -> Result<setup::ChoicesView, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let models = state
            .config
            .lock()
            .map_err(|e| e.to_string())?
            .models
            .clone();
        let store = state.keys.as_ref();
        Ok(setup::choices(
            &models,
            store,
            |p| setup::list_models(p, store),
            yeobaek_brain::cli::available(),
        ))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 키를 키체인에 넣는다. 넣기 전에 그 회사에 한 번 확인한다(몇 초 걸릴 수 있어 따로 돈다).
/// 키는 여기서 키체인으로만 간다. 기록, 설정, 로그에 쓰지 않는다
#[tauri::command]
async fn save_key(provider: String, key: String, app: AppHandle) -> Result<KeySaved, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let saved = setup::save_key(state.keys.as_ref(), &provider, &key, |k| {
            setup::check_key(&provider, k)
        })?;
        drop(key);
        let config = state.config.lock().map_err(|e| e.to_string())?.clone();
        state.reconnect(&config);
        Ok(saved)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 키체인에서 키를 지운다
#[tauri::command]
fn delete_key(provider: String, state: State<'_, AppState>) -> Result<SetupView, String> {
    if !yeobaek_brain::keys::PROVIDERS
        .iter()
        .any(|(p, _, _)| *p == provider)
    {
        return Err("키를 넣을 수 없는 회사입니다".into());
    }
    state.keys.delete(&provider).map_err(|e| e.to_string())?;
    let config = state.config.lock().map_err(|e| e.to_string())?.clone();
    state.reconnect(&config);
    setup_view(state)
}

#[tauri::command]
fn save_models(models: Models, state: State<'_, AppState>) -> Result<SetupView, String> {
    let config = setup::save_models(&config_path()?, models)?;
    state.set_config(config);
    setup_view(state)
}

/// 쓰는 화면의 글씨. 화면이 처음 뜰 때 받는다
#[tauri::command]
fn editor_settings(state: State<'_, AppState>) -> Result<yeobaek_brain::config::Editor, String> {
    Ok(state
        .config
        .lock()
        .map_err(|e| e.to_string())?
        .editor
        .clone())
}

/// 글씨를 저장한다. 저장한 값(맞춘 값)을 돌려준다
#[tauri::command]
fn save_editor(
    editor: yeobaek_brain::config::Editor,
    state: State<'_, AppState>,
) -> Result<yeobaek_brain::config::Editor, String> {
    let config = setup::save_editor(&config_path()?, &editor)?;
    // 글씨만 바뀌었다: 두뇌는 다시 잇지 않는다
    let saved = config.editor.clone();
    state.config.lock().map_err(|e| e.to_string())?.editor = saved.clone();
    Ok(saved)
}

/// 자료원 화면
#[tauri::command]
fn sources_view(state: State<'_, AppState>) -> Result<Vec<sources::SourceView>, String> {
    source_views(&state)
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
async fn plan_sources(ask: String, app: AppHandle) -> Result<sources::PlanView, String> {
    tauri::async_runtime::spawn_blocking(move || {
        if yeobaek_library::redact::scrub(&ask).1 > 0 {
            return Err("키나 비밀번호처럼 보이는 글이 있어 보내지 않았습니다".into());
        }
        let known = sources::known(&yeobaek_brain::sources::shared())?;
        let req = yeobaek_brain::manage::ManageRequest::new(&ask, known)?;
        let routed = app
            .state::<AppState>()
            .chat
            .manage(&req)
            .map_err(|e| e.to_string())?;
        Ok(sources::PlanView {
            plan: routed.answer,
            model: routed.model,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 때가 된 자료원에서 새 글을 가져온다. 새 글이 있으면 지금 글과 견주어 카드로 만들고 화면에 알린다
fn poll_feeds(app: &AppHandle) {
    let state = app.state::<AppState>();
    let shared = yeobaek_brain::sources::shared();
    if state
        .feeds
        .poll(&shared, &yeobaek_brain::reference::latest, now_ms)
        == 0
    {
        return;
    }
    // 열어 둔 글이 없으면 모아 두기만 한다
    let added = with_session(&state, |s| {
        let ask = s.feed_ask(clock())?;
        let found = state.feeds.matching(&shared, &ask.terms);
        s.add_feed_cards(&ask, &found, now_ms())
    });
    if let Ok(added) = added
        && added > 0
    {
        let _ = app.emit("collected", CollectedNote { added, error: None });
    }
}

/// 자료원 하나를 켜고 끄거나 하루 횟수를 바꾼다. 바로 듣는다(두뇌를 다시 잇지 않는다)
#[tauri::command]
fn save_source(
    id: String,
    on: bool,
    per_day: u32,
    every_hours: u32,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<sources::SourceView>, String> {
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
        std::thread::spawn(move || poll_feeds(&app));
    }
    source_views(&state)
}

/// 등록하기 전에 불러와 본다. 키는 이 요청에만 쓰고 남기지 않는다
#[tauri::command]
async fn inspect_source(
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
fn add_source(
    draft: yeobaek_brain::custom::Custom,
    key: String,
    state: State<'_, AppState>,
) -> Result<Vec<sources::SourceView>, String> {
    let shared = yeobaek_brain::sources::shared();
    let config = sources::add(&config_path()?, &shared, state.keys.as_ref(), &draft, &key)?;
    keep_sources(&state, config)?;
    source_views(&state)
}

/// 등록한 자료원과 그 키를 지운다
#[tauri::command]
fn remove_source(
    id: String,
    state: State<'_, AppState>,
) -> Result<Vec<sources::SourceView>, String> {
    let shared = yeobaek_brain::sources::shared();
    let config = sources::remove(&config_path()?, &shared, state.keys.as_ref(), &id)?;
    keep_sources(&state, config)?;
    state.feeds.forget(&id)?;
    source_views(&state)
}

fn keep_sources(state: &AppState, config: Config) -> Result<(), String> {
    let mut c = state.config.lock().map_err(|e| e.to_string())?;
    c.sources = config.sources;
    c.custom = config.custom;
    Ok(())
}

/// 자료원에 한 번 물어 연결을 확인한다. 결과는 "마지막 결과"로 보인다
#[tauri::command]
async fn check_source(id: String, app: AppHandle) -> Result<Vec<sources::SourceView>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let shared = yeobaek_brain::sources::shared();
        shared.allow(&id, yeobaek_brain::sources::Call::Lookup)?;
        use yeobaek_brain::sources::{ARXIV, CROSSREF};
        if [ARXIV, CROSSREF].contains(&id.as_str()) {
            yeobaek_brain::scholar::probe(&id)?;
        } else {
            yeobaek_brain::reference::probe(&id)?;
        }
        source_views(&app.state::<AppState>())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 서재를 고른다. 동기화 폴더와 네트워크 드라이브는 까닭을 돌려준다
#[tauri::command]
fn choose_library(
    path: PathBuf,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<SetupView, String> {
    let (lib, config) = setup::choose_library(&config_path()?, &path, &RealProbe)?;
    *state.library.lock().map_err(|e| e.to_string())? = Some(lib);
    state.set_config(config);
    spawn_reindex(app);
    setup_view(state)
}

/// Claude Code 지난 대화를 가져온다(가져오기를 켠다)
#[tauri::command]
async fn import_sessions(app: AppHandle) -> Result<Imported, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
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
    .map_err(|e| e.to_string())?
}

fn current_library(state: &AppState) -> Option<Library> {
    state.library.lock().ok()?.clone()
}

/// 서재에서 찾는다. 색인이 바쁘면(훑는 중) 기다리지 않고 `None`
fn try_search(
    state: &AppState,
    query: &str,
    limit: usize,
    exclude: Option<&str>,
) -> Option<Vec<Hit>> {
    let mut guard = state.index.try_lock().ok()?;
    if guard.is_none() {
        *guard = Some(Index::open(&setup::index_path().ok()?).ok()?);
    }
    Some(guard.as_ref()?.search(query, limit, exclude))
}

/// 지금 글의 서재 안 경로(찾을 때 뺀다)
fn current_locator(lib: &Library, state: &AppState) -> Option<String> {
    let guard = state.session.lock().ok()?;
    lib.locator(guard.as_ref()?.path())
}

/// 쓰는 곳 문단으로 서재를 찾아 세션 맥락에 넣는다. 색인이 바쁘면 지난 결과를 그대로 둔다
fn refresh_library(state: &AppState, cursor: Option<usize>) {
    let Some(lib) = current_library(state) else {
        return;
    };
    let Some((query, path)) = state.session.lock().ok().and_then(|g| {
        let s = g.as_ref()?;
        Some((s.library_query(cursor), s.path().to_path_buf()))
    }) else {
        return;
    };
    let exclude = lib.locator(&path);
    let Some(hits) = try_search(state, &query, library::CONTEXT_HITS, exclude.as_deref()) else {
        return;
    };
    if let Ok(mut g) = state.session.lock()
        && let Some(s) = g.as_mut().filter(|s| s.path() == path)
    {
        s.set_library(hits);
    }
}

/// 서재를 뒤에서 다시 훑는다(바뀐 파일만 읽는다). 끝나면 화면에 알린다
fn spawn_reindex(app: AppHandle) {
    let state = app.state::<AppState>();
    if state.reindexing.swap(true, Ordering::SeqCst) {
        return;
    }
    let handle = app.clone();
    std::thread::spawn(move || {
        let state = handle.state::<AppState>();
        let r = reindex_now(&state);
        state.reindexing.store(false, Ordering::SeqCst);
        match r {
            Ok(r) => {
                if !r.failed.is_empty() {
                    eprintln!("서재 파일 {}개를 읽지 못했습니다", r.failed.len());
                }
                let _ = handle.emit("library-indexed", r);
            }
            Err(e) => eprintln!("{e}"),
        }
    });
}

fn reindex_now(state: &AppState) -> Result<Reindexed, String> {
    let lib = current_library(state).ok_or("서재를 먼저 골라 주세요")?;
    with_index(state, |idx| Ok(idx.reindex(&lib, now_ms())))
}

#[derive(Serialize)]
struct MaterialsAdded {
    added: Vec<Added>,
    failed: Vec<String>,
    indexed: Reindexed,
}

/// 밖의 파일을 서재 `자료/`로 복사해 들이고 색인한다. 원본은 건드리지 않는다
#[tauri::command]
async fn add_materials(paths: Vec<PathBuf>, app: AppHandle) -> Result<MaterialsAdded, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let lib = current_library(&state).ok_or("서재를 먼저 골라 주세요")?;
        let (added, failed) = with_index(&state, |idx| {
            let mut added = Vec::new();
            let mut failed = Vec::new();
            for p in &paths {
                match lib.add_material(idx, p) {
                    Ok(a) => added.push(a),
                    Err(e) => failed.push(e),
                }
            }
            Ok((added, failed))
        })?;
        let indexed = reindex_now(&state)?;
        Ok(MaterialsAdded {
            added,
            failed,
            indexed,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 패널의 서재 찾기. 지금 쓰는 글은 뺀다
#[tauri::command]
async fn search_library(query: String, app: AppHandle) -> Result<Vec<Hit>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let lib = current_library(&state).ok_or("서재를 먼저 골라 주세요")?;
        let exclude = current_locator(&lib, &state);
        with_index(&state, |idx| Ok(idx.search(&query, 20, exclude.as_deref())))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 서재에 새 글을 만든다. 경로를 돌려주면 화면이 연다
#[tauri::command]
fn new_doc(title: String, state: State<'_, AppState>) -> Result<String, String> {
    let lib = state.library.lock().map_err(|e| e.to_string())?;
    let lib = lib.as_ref().ok_or("서재를 먼저 골라 주세요")?;
    lib.new_doc(&title).map(|p| p.display().to_string())
}

#[derive(Serialize)]
struct Opened {
    path: String,
    text: String,
    purpose: PurposeView,
    now: Now,
    cards: Vec<Card>,
    chat: ChatView,
    review: ReviewView,
    predictions: PredictView,
    blocks: Vec<BlockView>,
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
fn open_doc(path: PathBuf, app: AppHandle, state: State<'_, AppState>) -> Result<Opened, String> {
    // 서재의 글과 자료가 앱 밖에서 바뀌었을 수 있다. 바뀐 파일만 다시 읽는다
    spawn_reindex(app);
    let c = clock();
    let mut guard = state.session.lock().map_err(|e| e.to_string())?;
    // 앞의 글의 세션을 먼저 닫는다(압축). 같은 글을 다시 열 때 새 세션이 그것을 "닫지 못한 세션"으로 보지 않게
    if let Some(old) = guard.as_mut() {
        old.end_session(c.now_ms)?;
    }
    let opened = Session::open(&path).and_then(|(mut session, text)| {
        session.set_reviewing(state.reviewing.load(Ordering::SeqCst));
        session.suggesting = state.suggesting.load(Ordering::SeqCst);
        let opened = Opened {
            review: session.review_view()?,
            predictions: session.predictions_view()?,
            blocks: session.blocks_view()?,
            path: path.display().to_string(),
            text,
            purpose: session.purpose_view()?,
            now: session.now(c)?,
            cards: session.cards()?,
            chat: session.chat_view(None, c)?,
        };
        Ok((session, opened))
    });
    match opened {
        Ok((session, opened)) => {
            *guard = Some(session);
            Ok(opened)
        }
        Err(e) => {
            // 열지 못했으면 앞의 글을 그대로 이어 쓴다
            if let Some(old) = guard.as_mut() {
                old.begin_session(now_ms())?;
            }
            Err(e)
        }
    }
}

/// 대화창: 지난 대화, 지난 세션, 지금 들어갈 맥락 항목. `cursor`는 편집기 위치(UTF-16)
#[tauri::command]
fn chat_view(cursor: Option<usize>, state: State<'_, AppState>) -> Result<ChatView, String> {
    refresh_library(&state, cursor);
    with_session(&state, |s| s.chat_view(cursor, clock()))
}

/// 묻는다. 두뇌는 몇 초 걸리므로 화면을 막지 않게 따로 돈다. `exclude`는 칸에서 뺀 맥락 항목
#[tauri::command]
async fn ask(
    question: String,
    cursor: Option<usize>,
    exclude: Vec<String>,
    app: AppHandle,
) -> Result<Turn, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        refresh_library(&state, cursor);
        let (asking, path) = with_session(&state, |s| {
            Ok((
                s.begin_ask(&question, cursor, &exclude, clock())?,
                s.path().to_path_buf(),
            ))
        })?;
        let result = state.chat.ask(&asking.req);
        with_session(&state, |s| {
            if s.path() != path {
                return Err("그사이 다른 글을 열어 답을 버렸습니다".into());
            }
            s.finish_ask(&asking, &result, &today(), now_ms())
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 써줘 칸 아래 맥락 항목. `selection`은 고칠 글(편집기 위치 [from, to))
#[tauri::command]
fn write_context(
    cursor: Option<usize>,
    selection: Option<[usize; 2]>,
    state: State<'_, AppState>,
) -> Result<Vec<ContextItem>, String> {
    refresh_library(&state, cursor);
    with_session(&state, |s| s.write_context(cursor, selection, clock()))
}

/// 써줘. 미리보기만 돌려준다. 본문에 넣는 것은 화면이 넣기를 누를 때(편집으로) 한다
#[tauri::command]
async fn make(
    instruction: String,
    cursor: Option<usize>,
    selection: Option<[usize; 2]>,
    previous: Option<i64>,
    exclude: Vec<String>,
    research: bool,
    app: AppHandle,
) -> Result<Preview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        refresh_library(&state, cursor);
        let (making, path) = with_session(&state, |s| {
            Ok((
                s.begin_make(
                    &MakeAsk {
                        instruction,
                        cursor,
                        selection,
                        previous,
                        exclude,
                        research,
                    },
                    clock(),
                )?,
                s.path().to_path_buf(),
            ))
        })?;
        let result = state.writer.make(&making.req);
        with_session(&state, |s| {
            if s.path() != path {
                return Err("그사이 다른 글을 열어 미리보기를 버렸습니다".into());
            }
            s.finish_make(&making, &result, &today(), now_ms())
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 빈 블록을 만든다(`chart`, `table`, `quote`). 화면은 받은 번호로 그 자리에 자리 줄을 넣고 [`make_block`]을 부른다
#[tauri::command]
fn new_block(kind: String, state: State<'_, AppState>) -> Result<i64, String> {
    let kind = yeobaek_brain::block::BlockKind::parse(&kind)
        .ok_or_else(|| format!("모르는 블록입니다: {kind}"))?;
    with_session(&state, |s| s.new_block(kind, now_ms()))
}

/// 고른 모델 하나로 블록을 만든다(블록마다 모델 고르기, 비교, 사진). 그 회사 연결을 이번에만 만든다
fn block_with(
    model: &str,
    req: &yeobaek_brain::block::BlockRequest,
) -> Result<Routed<yeobaek_brain::block::Checked>, BrainError> {
    let mut brain = yeobaek_brain::proxy::ModelRef::parse(model)?.connect()?;
    let answer = yeobaek_brain::make_block(brain.as_mut(), req)?;
    Ok(Routed {
        answer,
        brain: brain.name().to_string(),
        model: brain.model().to_string(),
    })
}

/// 블록을 만들거나 고친다(새 버전). 쓰는 동안 뒤에서 돈다. 근거 확인을 지난 것만 버전이 된다.
/// `model`을 주면 그 모델로(없으면 써줘 모델, 사진은 사진 모델), `compare`면 지금 버전을 두고 비교 후보로 만든다
#[tauri::command]
async fn make_block(
    id: i64,
    instruction: String,
    cursor: Option<usize>,
    exclude: Vec<String>,
    model: Option<String>,
    compare: Option<bool>,
    app: AppHandle,
) -> Result<BlockView, String> {
    let compare = compare.unwrap_or(false);
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        refresh_library(&state, cursor);
        let (blocking, path) = with_session(&state, |s| {
            Ok((
                s.begin_block(id, &instruction, cursor, &exclude, compare, clock())?,
                s.path().to_path_buf(),
            ))
        })?;
        let chosen = match model.filter(|m| !m.trim().is_empty()) {
            Some(m) => Ok(Some(m)),
            None if blocking.req.kind == yeobaek_brain::block::BlockKind::Photo => {
                match state.writer.models().map(|m| m.photo) {
                    Ok(p) if !p.trim().is_empty() => Ok(Some(p)),
                    Ok(_) => Err(BrainError::Unavailable(
                        "사진 모델을 고르지 않았습니다. 설정에서 골라 주세요".into(),
                    )),
                    Err(e) => Err(e),
                }
            }
            None if compare => Err(BrainError::Unavailable("비교할 모델을 골라 주세요".into())),
            None => Ok(None),
        };
        let result = match chosen {
            Ok(Some(m)) => block_with(&m, &blocking.req),
            Ok(None) => state.writer.block(&blocking.req),
            Err(e) => Err(e),
        };
        with_session(&state, |s| {
            if s.path() != path {
                return Err("그사이 다른 글을 열어 블록을 버렸습니다".into());
            }
            s.finish_block(&blocking, &result, &today(), now_ms(), compare)
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 카드를 끌어다 놓은 블록(11-3). 인용은 모델 없이 카드의 구절 그대로, 표·도표는 그 카드의 구절만 근거로
/// 블록 모델이 숫자를 옮기고 제목은 비운다(캡션은 사용자가 쓴다)
#[tauri::command]
async fn card_block(id: i64, card: String, app: AppHandle) -> Result<BlockView, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let (blocking, path) = with_session(&state, |s| {
            Ok((
                s.begin_card_block(id, &card, clock())?,
                s.path().to_path_buf(),
            ))
        })?;
        if blocking.req.kind == yeobaek_brain::block::BlockKind::Quote {
            return with_session(&state, |s| {
                s.finish_card_quote(&blocking, &today(), now_ms())
            });
        }
        let mut result = state.writer.block(&blocking.req);
        block::without_title(&mut result);
        with_session(&state, |s| {
            if s.path() != path {
                return Err("그사이 다른 글을 열어 블록을 버렸습니다".into());
            }
            s.finish_block(&blocking, &result, &today(), now_ms(), false)
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 글만 읽기(11-2): 맥락 없는 모델이 본문만 읽는다. 사용자가 부를 때만
#[tauri::command]
async fn read_draft(app: AppHandle) -> Result<reading::ReadingView, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let (pending, path) = with_session(&state, |s| {
            Ok((s.begin_reading(now_ms())?, s.path().to_path_buf()))
        })?;
        let result = state.chat.read(&pending.req);
        with_session(&state, |s| {
            if s.path() != path {
                return Err("그사이 다른 글을 열어 읽기를 버렸습니다".into());
            }
            s.finish_reading(&pending, &result, &today(), now_ms())
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn reading_view(state: State<'_, AppState>) -> Result<reading::ReadingView, String> {
    with_session(&state, |s| s.reading_view())
}

#[tauri::command]
fn block_view(id: i64, state: State<'_, AppState>) -> Result<BlockView, String> {
    with_session(&state, |s| s.block_view(id))
}

/// 이전 버전으로 돌아가기
#[tauri::command]
fn set_block_version(
    id: i64,
    version: i64,
    state: State<'_, AppState>,
) -> Result<BlockView, String> {
    with_session(&state, |s| s.set_block_version(id, version, now_ms()))
}

#[tauri::command]
fn set_block_caption(
    id: i64,
    caption: String,
    state: State<'_, AppState>,
) -> Result<BlockView, String> {
    with_session(&state, |s| s.set_block_caption(id, &caption))
}

/// 편집을 기록한다. `idle`이면 입력이 멈춘 것이고, 그때만 "지금"을 돌려준다.
/// 멈췄고 보낼 때가 되었으면 차면 보내기를 뒤에서 시작한다
#[tauri::command]
fn record_edits(
    edits: Vec<Edit>,
    idle: bool,
    path: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Status, String> {
    let c = clock();
    let (mut status, pending, due, review, suggest) = with_doc(&state, &path, |s| {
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
        let review = if idle {
            s.take_review(c, state.collector.review_hold(&today()), false)?
        } else {
            None
        };
        let suggest = if idle {
            s.take_suggest(c, state.collector.suggest_hold(&today()))?
        } else {
            None
        };
        Ok((status, pending, s.take_library_due(), review, suggest))
    })?;
    // 서재 카드는 모델 없이 바로 만든다(색인이 바쁘면 이번은 건너뛴다)
    if let Some(ask) = &due
        && let Some(lib) = current_library(&state)
    {
        let exclude = current_locator(&lib, &state);
        if let Some(hits) = try_search(
            &state,
            &ask.terms.join(" "),
            library::CARD_HITS,
            exclude.as_deref(),
        ) && !hits.is_empty()
        {
            let cards = with_session(&state, |s| {
                if s.add_library_cards(ask, &hits, now_ms())? > 0 {
                    s.cards().map(Some)
                } else {
                    Ok(None)
                }
            })?;
            if cards.is_some() {
                status.cards = cards;
            }
        }
    }
    // 모아 둔 새 글도 모델 없이 견준다
    if let Some(ask) = &due {
        let found = state
            .feeds
            .matching(&yeobaek_brain::sources::shared(), &ask.terms);
        if !found.is_empty() {
            let cards = with_session(&state, |s| {
                (s.add_feed_cards(ask, &found, now_ms())? > 0)
                    .then(|| s.cards())
                    .transpose()
            })?;
            status.cards = cards.or(status.cards);
        }
    }
    if let Some(p) = pending {
        spawn_collect(app.clone(), state.collector.clone(), p);
    }
    if let Some(p) = suggest {
        spawn_suggest(app.clone(), state.collector.clone(), p);
    }
    if let Some(r) = review {
        spawn_review(app, state.collector.clone(), r);
    }
    Ok(status)
}

/// 쓸거리 추천을 받는다. 사용자가 눌렀을 때. 대화 두뇌로 부르고 하루 한도에 걸지 않는다
#[tauri::command]
async fn suggest_now(app: AppHandle) -> Result<suggest::SuggestView, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let pending = with_session(&state, |s| s.begin_suggest(clock(), false))?;
        let result = state.chat.suggest(&pending.req);
        with_session(&state, |s| {
            if s.path() != pending.path {
                return Err("그사이 다른 글을 열어 추천을 버렸습니다".into());
            }
            s.finish_suggest(&pending, &result, Some(&today()), now_ms())
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 변환(11-4): 형식만 바꾼다. 모델도 네트워크도 쓰지 않는다. `save`면 글 폴더 `변환/`에 쓴다.
/// 조판은 몇 초 걸릴 수 있어 글을 붙들지 않고 따로 돌린다
#[tauri::command]
async fn convert_doc(
    ask: convert::ConvertAsk,
    path: String,
    app: AppHandle,
) -> Result<convert::ConvertView, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let job = with_doc(&state, &path, |s| s.convert_job(&ask))?;
        let made = job.run()?;
        if !ask.save {
            return Ok(made.view);
        }
        with_doc(&state, &path, |s| s.save_converted(made, now_ms()))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn convert_start(path: String, state: State<'_, AppState>) -> Result<convert::Start, String> {
    with_doc(&state, &path, |s| {
        Ok(convert::Start {
            title: s.default_title(),
            paper: s.paper_info()?,
        })
    })
}

/// 논문 정보 칸. 고친 뒤 멈추거나 화면을 떠날 때 온다
#[tauri::command]
fn save_paper_info(
    info: convert::PaperInfo,
    path: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    with_doc(&state, &path, |s| s.save_paper_info(&info))
}

#[tauri::command]
fn suggest_view(state: State<'_, AppState>) -> Result<suggest::SuggestView, String> {
    with_session(&state, |s| s.suggest_view())
}

#[tauri::command]
fn dismiss_suggestion(
    event: i64,
    index: usize,
    state: State<'_, AppState>,
) -> Result<suggest::SuggestView, String> {
    with_session(&state, |s| s.dismiss_suggestion(event, index, now_ms()))
}

/// "멈추면 저절로"를 켜고 끈다. 켜도 바로 부르지 않고 다음 멈춤을 기다린다
#[tauri::command]
fn set_suggesting(on: bool, state: State<'_, AppState>) -> Result<(), String> {
    state.suggesting.store(on, Ordering::SeqCst);
    if let Some(s) = state.session.lock().map_err(|e| e.to_string())?.as_mut() {
        s.suggesting = on;
    }
    Ok(())
}

/// 잠금 밖에서 추천을 부르고, 끝나면 세션을 다시 잠가 결과를 넣는다
fn spawn_suggest(app: AppHandle, collector: Arc<Collector>, p: suggest::PendingSuggest) {
    if !collector.start_suggest() {
        return;
    }
    std::thread::spawn(move || {
        let result = collector.suggest(&p.req, &today());
        let state = app.state::<AppState>();
        let added = state.session.lock().ok().and_then(|mut guard| {
            let s = guard.as_mut().filter(|s| s.path() == p.path)?;
            s.finish_suggest(&p, &result, None, now_ms()).ok()
        });
        collector.finish_suggest();
        let _ = app.emit(
            "suggested",
            CollectedNote {
                added: added.map_or(0, |v| v.items.len()),
                error: result.err().map(|e| format!("쓸거리 추천: {e}")),
            },
        );
    });
}

/// 검토 보기를 켜고 끈다. 켜면 바로 한 번 검토한다(쉬는 시간을 보지 않는다)
#[tauri::command]
fn set_review(on: bool, app: AppHandle, state: State<'_, AppState>) -> Result<ReviewView, String> {
    state.reviewing.store(on, Ordering::SeqCst);
    let mut guard = state.session.lock().map_err(|e| e.to_string())?;
    let Some(s) = guard.as_mut() else {
        return Ok(ReviewView {
            on,
            claims: vec![],
            waiting: 0,
        });
    };
    s.set_reviewing(on);
    let pending = s.take_review(clock(), state.collector.review_hold(&today()), true)?;
    let view = s.review_view()?;
    drop(guard);
    if let Some(r) = pending {
        spawn_review(app, state.collector.clone(), r);
    }
    Ok(view)
}

#[tauri::command]
fn review_view(state: State<'_, AppState>) -> Result<ReviewView, String> {
    with_session(&state, |s| s.review_view())
}

/// 잠금 밖에서 검토를 부르고, 끝나면 세션을 다시 잠가 결과를 넣는다
fn spawn_review(app: AppHandle, collector: Arc<Collector>, p: PendingReview) {
    if !collector.start_review() {
        return;
    }
    std::thread::spawn(move || {
        let result = collector.review(&p.req, &today());
        let state = app.state::<AppState>();
        let added = state.session.lock().ok().and_then(|mut guard| {
            let s = guard.as_mut().filter(|s| s.path() == p.path)?;
            s.add_review(&p, &result, now_ms())
                .inspect_err(|e| eprintln!("{e}"))
                .ok()
        });
        collector.finish_review();
        let error = match &result {
            Err(e) => Some(format!("검토: {e}")),
            Ok(_) => None,
        };
        let _ = app.emit(
            "reviewed",
            CollectedNote {
                added: added.unwrap_or(0),
                error,
            },
        );
    });
}

/// 잠금 밖에서 두뇌를 부르고, 끝나면 세션을 다시 잠가 카드를 쌓는다
fn spawn_collect(app: AppHandle, collector: Arc<Collector>, p: Pending) {
    if !collector.start() {
        return;
    }
    std::thread::spawn(move || {
        let result = collector.run(&p, &today());
        let state = app.state::<AppState>();
        let (added, due) = state
            .session
            .lock()
            .ok()
            .and_then(|mut guard| {
                let s = guard.as_mut().filter(|s| s.path() == p.path)?;
                let added = s
                    .add_gathered(&p, &result, now_ms())
                    .inspect_err(|e| eprintln!("{e}"))
                    .ok()?;
                Some((added, s.take_predicted_due()))
            })
            .unwrap_or_default();
        collector.finish();
        // 새로 예측한 주제는 서재에서도 모델 없이 찾아 그 예측에 묶는다(색인이 바쁘면 건너뛴다)
        let mut added = added;
        if !due.is_empty()
            && let Some(lib) = current_library(&state)
        {
            let exclude = current_locator(&lib, &state);
            for ask in due {
                let Some(hits) = try_search(
                    &state,
                    &ask.terms.join(" "),
                    library::CARD_HITS,
                    exclude.as_deref(),
                ) else {
                    continue;
                };
                added += state
                    .session
                    .lock()
                    .ok()
                    .and_then(|mut g| {
                        let s = g.as_mut().filter(|s| s.path() == p.path)?;
                        s.add_library_cards(&ask, &hits, now_ms()).ok()
                    })
                    .unwrap_or(0);
            }
        }
        let error = match &result {
            Err(e) => Some(format!("자동 수집: {e}")),
            Ok(_) => None,
        };
        let _ = app.emit("collected", CollectedNote { added, error });
    });
}

/// 패널 "곧 필요할 것"
#[tauri::command]
fn predictions_view(state: State<'_, AppState>) -> Result<PredictView, String> {
    with_session(&state, |s| s.predictions_view())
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
fn resync(text: String, path: String, state: State<'_, AppState>) -> Result<Status, String> {
    with_doc(&state, &path, |s| Ok(s.resync(&text)))
}

#[tauri::command]
fn save_doc(text: String, path: String, state: State<'_, AppState>) -> Result<Status, String> {
    with_doc(&state, &path, |s| s.save(&text, now_ms()))
}

/// 화면이 본 글이 아직 열려 있을 때만. 글을 바꾸는 사이에 온 늦은 부탁이 다른 글에 쓰지 않게 한다
fn with_doc<T>(
    state: &State<'_, AppState>,
    path: &str,
    f: impl FnOnce(&mut Session) -> Result<T, String>,
) -> Result<T, String> {
    with_session(state, |s| {
        if s.path().display().to_string() != path {
            return Err("그사이 다른 글을 열었습니다".into());
        }
        f(s)
    })
}

fn with_session<T>(
    state: &State<'_, AppState>,
    f: impl FnOnce(&mut Session) -> Result<T, String>,
) -> Result<T, String> {
    let mut guard = state.session.lock().map_err(|e| e.to_string())?;
    let session = guard.as_mut().ok_or("열린 글이 없습니다")?;
    f(session)
}

/// 화면이 닫기 물음에 답하지 않으면 이만큼 기다린 뒤 앱이 대신 저장하고 닫는다
const CLOSE_WAIT: Duration = Duration::from_secs(5);

/// 창을 닫거나 앱을 끄려 한다. 바로 닫지 않고 화면에 저장을 부탁한다(`close-requested`).
/// 화면이 받았다고 하면(`close_ack`) 화면이 저장하고 `close_now`나 `close_cancel`로 답한다.
/// 받지도 않으면(화면이 멈춤) 앱이 든 본문 사본으로 저장하고 닫는다
fn begin_close(app: &AppHandle) {
    let state = app.state::<AppState>();
    if state.closing.load(Ordering::SeqCst) != 0 {
        return; // 이미 묻는 중
    }
    let ask = now_ms().max(1);
    state.closing.store(ask, Ordering::SeqCst);
    state.close_acked.store(false, Ordering::SeqCst);
    if app.emit("close-requested", ()).is_err() {
        save_and_exit(app);
        return;
    }
    let handle = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(CLOSE_WAIT);
        let state = handle.state::<AppState>();
        if state.closing.load(Ordering::SeqCst) == ask && !state.close_acked.load(Ordering::SeqCst)
        {
            eprintln!("화면이 답하지 않아 앱이 든 본문으로 저장하고 닫습니다");
            save_and_exit(&handle);
        }
    });
}

fn save_and_exit(app: &AppHandle) {
    let state = app.state::<AppState>();
    if let Ok(mut g) = state.session.lock()
        && let Some(s) = g.as_mut()
        && let Err(e) = s.save_own_copy(now_ms())
    {
        eprintln!("닫기 전에 저장하지 못했습니다: {e}");
    }
    exit_now(app);
}

fn exit_now(app: &AppHandle) {
    app.state::<AppState>()
        .may_exit
        .store(true, Ordering::SeqCst);
    app.exit(0);
}

/// 화면이 닫기 물음을 받았다
#[tauri::command]
fn close_ack(state: State<'_, AppState>) {
    state.close_acked.store(true, Ordering::SeqCst);
}

/// 화면이 저장을 마쳤다(또는 사용자가 저장하지 않고 닫기로 했다)
#[tauri::command]
fn close_now(app: AppHandle) {
    exit_now(&app);
}

/// 사용자가 닫기를 그만뒀다(저장하지 못해 물었더니 "취소")
#[tauri::command]
fn close_cancel(state: State<'_, AppState>) {
    state.closing.store(0, Ordering::SeqCst);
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
    sources::start(
        &yeobaek_brain::sources::shared(),
        config_error.is_none().then_some(&config),
        Arc::new(OsKeychain),
        config::data_dir()
            .ok()
            .map(|d| d.join("sources.db"))
            .as_deref(),
        today,
    );
    let chat = Lane::new(Role::Chat, &config.models);
    let writer = Lane::new(Role::Make, &config.models);
    // 서재는 설정에 적힌 것을 다시 검사하지 않고 연다(고를 때 검사했다). 폴더가 사라졌으면 첫 실행으로 돌아간다
    let library = config
        .library
        .root
        .as_ref()
        .and_then(|r| r.is_dir().then(|| Library::init(r).ok()).flatten());
    let import_on_start = config.import.claude_code && library.is_some();
    let has_library = library.is_some();
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState {
            session: Mutex::new(None),
            initial: std::env::args_os().nth(1).map(PathBuf::from),
            feeds: feeds::Feeds::open(
                config::data_dir()
                    .ok()
                    .map(|d| d.join("sources.db"))
                    .as_deref(),
            ),
            collector: Arc::new(Collector::new(config.clone(), usage_db.as_deref())),
            chat,
            writer,
            config: Mutex::new(config),
            keys: Arc::new(OsKeychain),
            library: Mutex::new(library),
            index: Mutex::new(None),
            reindexing: AtomicBool::new(false),
            may_exit: AtomicBool::new(false),
            closing: AtomicU64::new(0),
            close_acked: AtomicBool::new(false),
            reviewing: AtomicBool::new(false),
            suggesting: AtomicBool::new(false),
        })
        .on_window_event(|window, event| {
            // 저장하지 않은 글을 묻지 않고 버리지 않는다: 닫기 전에 화면에 저장을 부탁한다
            if let WindowEvent::CloseRequested { api, .. } = event {
                let app = window.app_handle();
                if !app.state::<AppState>().may_exit.load(Ordering::SeqCst) {
                    api.prevent_close();
                    begin_close(app);
                }
            }
        })
        .setup(move |app| {
            // 앱이 켜져 있는 동안 1분마다 때가 된 자료원이 있는지 본다
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                loop {
                    std::thread::sleep(FEED_TICK);
                    poll_feeds(&handle);
                }
            });
            // 서재를 뒤에서 훑는다(처음이면 전부, 다음부터는 바뀐 파일만)
            if has_library {
                spawn_reindex(app.handle().clone());
            }
            // 가져오기를 켜 두었으면 앱을 열 때 새 대화를 더 가져온다(바뀐 파일만 읽는다)
            if import_on_start {
                let handle = app.handle().clone();
                std::thread::spawn(move || {
                    let state = handle.state::<AppState>();
                    let Some(dir) = claude_code::default_dir() else {
                        return;
                    };
                    let Some(lib) = current_library(&state) else {
                        return;
                    };
                    let found = claude_code::scan(&dir);
                    let r = with_index(&state, |idx| {
                        Ok(idx.import_claude_code(&lib, &found, now_ms()))
                    });
                    match r {
                        Ok(r) if !r.failed.is_empty() => {
                            eprintln!("지난 대화 {}개를 가져오지 못했습니다", r.failed.len())
                        }
                        Err(e) => eprintln!("{e}"),
                        _ => {}
                    }
                });
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            open_doc,
            record_edits,
            resync,
            save_doc,
            save_purpose,
            list_cards,
            chat_view,
            ask,
            write_context,
            make,
            initial_path,
            setup_view,
            editor_settings,
            read_draft,
            card_block,
            reading_view,
            save_editor,
            sources_view,
            save_source,
            check_source,
            inspect_source,
            plan_sources,
            add_source,
            remove_source,
            model_choices,
            save_key,
            delete_key,
            save_models,
            choose_library,
            import_sessions,
            new_doc,
            add_materials,
            search_library,
            close_ack,
            close_now,
            close_cancel,
            convert_doc,
            convert_start,
            save_paper_info,
            suggest_now,
            suggest_view,
            dismiss_suggestion,
            set_suggesting,
            set_review,
            review_view,
            predictions_view,
            new_block,
            make_block,
            block_view,
            set_block_version,
            set_block_caption
        ])
        .build(tauri::generate_context!())
        .expect("여백을 시작하지 못했습니다")
        .run(|app, event| {
            // ⌘Q 등으로 앱을 끄려 할 때도 창 닫기와 같이 먼저 저장한다
            if let RunEvent::ExitRequested { api, .. } = &event
                && !app.state::<AppState>().may_exit.load(Ordering::SeqCst)
            {
                api.prevent_exit();
                begin_close(app);
                return;
            }
            // 앱을 끌 때 세션을 닫는다(압축). 갑자기 꺼지면 다음에 글을 열 때 닫는다
            if let RunEvent::Exit = event
                && let Ok(mut guard) = app.state::<AppState>().session.lock()
                && let Some(s) = guard.as_mut()
                && let Err(e) = s.end_session(now_ms())
            {
                eprintln!("{e}");
            }
        });
}
