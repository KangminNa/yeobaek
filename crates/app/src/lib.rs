//! 여백 데스크톱 앱. 화면(ui/)은 편집기와 패널을 그리고, 파일과 기록은 여기(Rust)가 맡는다.
//! 화면에 파일 권한을 주지 않는다: 화면은 열기 대화상자로 경로만 고르고, 읽기·쓰기는 명령으로 부탁한다.

pub mod beside;
pub mod block;
pub mod cite;
pub mod collect;
mod commands;
pub mod convert;
pub mod doc_place;
pub mod feeds;
mod library;
pub mod lost;
mod open;
mod place;
pub mod predict;
pub mod publish;
pub mod reading;
pub mod review;
pub mod session;
pub mod setup;
pub mod sources;
pub mod spent;
mod state;
pub mod suggest;
pub mod talk;
mod terminal;
pub mod write;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use std::panic::{AssertUnwindSafe, catch_unwind};

use tauri::{Manager, RunEvent, WindowEvent};
use yeobaek_brain::config;
use yeobaek_brain::keys::OsKeychain;
use yeobaek_brain::proxy::Role;
use yeobaek_library::{Library, claude_code, root};

use crate::collect::Collector;
use crate::commands::auto::poll_feeds;
use crate::commands::close::begin_close;
use crate::commands::library::{current_library, spawn_reindex, with_index};
use crate::session::now_ms;
use crate::state::{AppState, Lane, today};

const FEED_TICK: std::time::Duration = std::time::Duration::from_secs(60);

pub fn run() {
    let (config, config_error) = config::load_most();
    if let Some(e) = &config_error {
        eprintln!("{e}");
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
    let suggester = Lane::new(Role::Make, &config.models);
    // 서재는 설정에 적힌 것을 다시 검사하지 않고 연다(고를 때 검사했다). 폴더가 사라졌으면 첫 실행으로 돌아간다
    let library = config
        .library
        .root
        .as_ref()
        .and_then(|r| r.is_dir().then(|| Library::init(r).ok()).flatten());
    // 서재를 고른 뒤 iCloud "데스크탑 및 문서"를 켰을 수 있다. 그러면 지난 대화를 더 넣지 않는다(글은 doc_place가 막는다)
    let import_on_start = config.import.claude_code
        && library
            .as_ref()
            .is_some_and(|l| root::check(l.root(), &root::RealProbe).is_ok());
    let has_library = library.is_some();
    let mut builder = tauri::Builder::default();
    if cfg!(target_os = "macos") {
        builder = builder.menu(commands::close::menu);
    }
    builder
        .on_menu_event(|app, event| {
            if event.id() == commands::close::QUIT {
                begin_close(app);
            }
        })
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
            collector: Collector::new(config.clone(), usage_db.as_deref()),
            chat,
            writer,
            suggester,
            config: Mutex::new(config),
            config_error,
            keys: Arc::new(OsKeychain),
            library: Mutex::new(library),
            index: Mutex::new(None),
            reindexing: AtomicBool::new(false),
            may_exit: AtomicBool::new(false),
            closing: AtomicU64::new(0),
            close_acked: AtomicBool::new(false),
            reviewing: AtomicBool::new(false),
            suggesting: AtomicBool::new(false),
            beside: AtomicBool::new(false),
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
                    // 한 번 넘어져도 다음 1분에 다시 본다
                    let _ = catch_unwind(AssertUnwindSafe(|| poll_feeds(&handle)));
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
                        // 기다리는 사이 사용자가 끄고 지웠을 수 있다
                        if !state.config()?.import.claude_code {
                            return Ok(Default::default());
                        }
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
            commands::doc::place_doc,
            commands::doc::open_doc,
            commands::doc::record_edits,
            commands::doc::resync,
            commands::doc::save_doc,
            commands::doc::save_purpose,
            commands::doc::list_cards,
            commands::doc::set_card_off,
            commands::doc::open_source,
            commands::doc::cite,
            commands::doc::search_web,
            commands::doc::restore_lost,
            commands::doc::drop_lost,
            commands::asking::chat_view,
            commands::asking::ask,
            commands::asking::write_context,
            commands::asking::make,
            commands::doc::initial_path,
            commands::settings::setup_view,
            commands::settings::add_ai,
            commands::settings::remove_ai,
            commands::settings::check_ai,
            commands::settings::connect_cli,
            commands::settings::cli_state,
            commands::settings::editor_settings,
            commands::asking::read_draft,
            commands::blocks::card_block,
            commands::asking::reading_view,
            commands::settings::save_editor,
            commands::sources::sources_view,
            commands::sources::save_source,
            commands::sources::check_source,
            commands::sources::inspect_source,
            commands::sources::plan_sources,
            commands::sources::add_source,
            commands::sources::remove_source,
            commands::settings::model_choices,
            commands::settings::save_key,
            commands::settings::delete_key,
            commands::settings::save_models,
            commands::settings::choose_library,
            commands::settings::import_sessions,
            commands::settings::forget_sessions,
            commands::library::new_doc,
            commands::library::list_docs,
            commands::library::add_materials,
            commands::library::search_library,
            commands::close::ask_unsaved,
            commands::close::close_ack,
            commands::close::close_now,
            commands::close::close_cancel,
            commands::doc::convert_doc,
            commands::doc::convert_start,
            commands::doc::save_paper_info,
            commands::publish::publish_view,
            commands::publish::publish_setup,
            commands::publish::publish_preview,
            commands::publish::publish_doc,
            commands::publish::publish_remove,
            commands::publish::publish_live,
            commands::publish::publish_open,
            commands::asking::suggest_now,
            commands::asking::rewrite_suggestion,
            commands::auto::suggest_view,
            commands::auto::dismiss_suggestion,
            commands::auto::set_suggesting,
            commands::auto::beside_view,
            commands::auto::set_beside,
            commands::auto::clear_beside,
            commands::auto::set_review,
            commands::auto::review_view,
            commands::auto::predictions_view,
            commands::asking::spent_view,
            commands::blocks::new_block,
            commands::blocks::make_block,
            commands::blocks::block_view,
            commands::blocks::set_block_version,
            commands::blocks::set_block_caption
        ])
        .build(tauri::generate_context!())
        .expect("여백을 시작하지 못했습니다")
        .run(|app, event| {
            // 앱을 끄려 할 때도 창 닫기와 같이 먼저 저장한다
            if let RunEvent::ExitRequested { api, .. } = &event
                && !app.state::<AppState>().may_exit.load(Ordering::SeqCst)
            {
                api.prevent_exit();
                begin_close(app);
                return;
            }
            // 앱을 끌 때 저장 못 한 편집을 저장하고 세션을 닫는다(압축). 맥의 Dock에서 끄면 위를 거치지 않고 바로 온다. 갑자기 꺼지면 다음에 글을 열 때 닫는다
            if let RunEvent::Exit = event
                && let Ok(mut guard) = app.state::<AppState>().session.lock()
                && let Some(s) = guard.as_mut()
                && let Err(e) = s.leave(now_ms())
            {
                eprintln!("{e}");
            }
        });
}
