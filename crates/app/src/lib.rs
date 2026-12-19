//! 여백 데스크톱 앱. 화면(ui/)은 편집기와 패널을 그리고, 파일과 기록은 여기(Rust)가 맡는다.
//! 화면에 파일 권한을 주지 않는다: 화면은 열기 대화상자로 경로만 고르고, 읽기·쓰기는 명령으로 부탁한다.

pub mod collect;
pub mod session;
pub mod talk;
pub mod write;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, RunEvent, State};
use yeobaek_brain::config;
use yeobaek_brain::proxy::{Models, NoUsage, Proxy, Role, Routed};
use yeobaek_brain::verify::Verifier;
use yeobaek_brain::{AskRequest, BrainError, Made, MakeRequest};
use yeobaek_core::card::Card;
use yeobaek_core::edit::Edit;
use yeobaek_core::now::Now;
use yeobaek_core::purpose::PurposeKind;

use crate::collect::Collector;
use crate::session::{Clock, Pending, PurposeView, Session, Status, now_ms};
use crate::talk::{ChatView, ContextItem, Turn};
use crate::write::{MakeAsk, Preview};

struct AppState {
    session: Mutex<Option<Session>>,
    /// 실행할 때 준 글 경로(`yeobaek-app 본문.txt`). 화면이 처음 뜰 때 연다
    initial: Option<PathBuf>,
    collector: Arc<Collector>,
    chat: Lane,
    writer: Lane,
}

/// 역할 하나의 두뇌(대화, 써줘). 역할마다 따로 둔다(수집이나 써줘가 오래 걸려도 대화는 기다리지 않게).
/// 처음 부를 때 연결한다. 사용량은 답과 함께 글별 기록에 남기므로(`finish_ask`, `finish_make`) 여기서는 버린다
struct Lane {
    role: Role,
    models: Models,
    proxy: Mutex<Option<Proxy>>,
}

impl Lane {
    fn new(role: Role, models: &Models) -> Self {
        Self {
            role,
            models: models.clone(),
            proxy: Mutex::new(None),
        }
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
            *guard = Some(Proxy::connect_role(&self.models, self.role)?);
        }
        f(guard.as_mut().expect("방금 넣었다"))
    }

    fn ask(&self, req: &AskRequest) -> Result<Routed, BrainError> {
        self.with(|p| p.ask(req, &mut NoUsage))
    }

    /// 찾아 쓰기의 출처는 링크를 열어 구절을 확인한다. 시험 두뇌(`mock/`)일 때만 이 컴퓨터 안쪽 주소를 연다
    fn make(&self, req: &MakeRequest) -> Result<Routed<Made>, BrainError> {
        let check = if self.models.make.starts_with("mock/") {
            Verifier::allowing_local()?
        } else {
            Verifier::new()?
        };
        self.with(|p| p.make(req, &check, &mut NoUsage))
    }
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
    chat: ChatView,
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
    let c = clock();
    let mut guard = state.session.lock().map_err(|e| e.to_string())?;
    // 앞의 글의 세션을 먼저 닫는다(압축). 같은 글을 다시 열 때 새 세션이 그것을 "닫지 못한 세션"으로 보지 않게
    if let Some(old) = guard.as_mut() {
        old.end_session(c.now_ms)?;
    }
    let opened = Session::open(&path).and_then(|(session, text)| {
        let opened = Opened {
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
    let chat = Lane::new(Role::Chat, &config.models);
    let writer = Lane::new(Role::Make, &config.models);
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState {
            session: Mutex::new(None),
            initial: std::env::args_os().nth(1).map(PathBuf::from),
            collector: Arc::new(Collector::new(config, usage_db.as_deref())),
            chat,
            writer,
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
            initial_path
        ])
        .build(tauri::generate_context!())
        .expect("여백을 시작하지 못했습니다")
        .run(|app, event| {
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
