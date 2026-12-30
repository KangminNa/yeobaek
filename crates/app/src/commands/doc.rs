//! 글 명령: 열기, 편집 기록, 저장, 목적, 변환.

use std::path::PathBuf;
use std::sync::atomic::Ordering;

use serde::Serialize;
use tauri::{AppHandle, State, WebviewWindow};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
use yeobaek_core::card::Card;
use yeobaek_core::edit::Edit;
use yeobaek_core::now::Now;
use yeobaek_core::purpose::PurposeKind;
use yeobaek_library::root::{RealProbe, check_doc};

use crate::block::BlockView;
use crate::cite::Cited;
use crate::collect::Job;
use crate::commands::auto::{
    spawn_beside, spawn_cards, spawn_collect, spawn_review, spawn_suggest,
};
use crate::commands::library::spawn_reindex;
use crate::convert;
use crate::doc_place::{Place, copy, place};
use crate::lost::LostView;
use crate::predict::PredictView;
use crate::review::ReviewView;
use crate::session::{PurposeView, Session, Status, now_ms};
use crate::state::{AppState, aside, clock, today, with_doc, with_session};
use crate::talk::ChatView;

/// 처음 열 글: 실행할 때 준 경로, 없으면 서재에서 가장 최근에 고친 글
#[tauri::command]
pub(crate) fn initial_path(state: State<'_, AppState>) -> Option<String> {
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

#[derive(Serialize)]
pub(crate) struct Opened {
    path: String,
    /// 막대에 보일 제목
    title: String,
    text: String,
    purpose: PurposeView,
    now: Now,
    cards: Vec<Card>,
    chat: ChatView,
    review: ReviewView,
    predictions: PredictView,
    blocks: Vec<BlockView>,
    /// 저장하지 못하고 꺼진 글이 기록에 있다
    lost: Option<LostView>,
    /// 기록 파일이 깨져 새로 시작했다. 옮겨 둔 깨진 기록의 이름(`.yeobaek/` 안)
    damaged: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct PurposeSaved {
    purpose: PurposeView,
    status: Status,
}

/// 글을 열 자리를 정한다. 동기화 폴더의 글이면 서재에 사본을 만들지 묻고, 만들면 사본의 경로를, 그만두면 없음을 준다
#[tauri::command]
pub(crate) async fn place_doc(
    path: PathBuf,
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> Result<Option<String>, String> {
    let library = state.library.lock().map_err(|e| e.to_string())?.clone();
    let ask = match place(&path, library.as_ref(), &RealProbe)? {
        Place::Here => return Ok(Some(path.display().to_string())),
        Place::Copy(ask) => ask,
    };
    let dialog = window
        .dialog()
        .message(ask)
        .title("여백")
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            "사본 만들어 열기".into(),
            "취소".into(),
        ))
        .parent(&window);
    let yes = tauri::async_runtime::spawn_blocking(move || dialog.blocking_show())
        .await
        .map_err(|e| e.to_string())?;
    match library {
        Some(lib) if yes => copy(&path, &lib).map(|p| Some(p.display().to_string())),
        _ => Ok(None),
    }
}

/// 글을 연다. 동기화 폴더의 글은 열지 않는다: 옆에 기록을 만드는 곳이 여기이므로, 화면이 [`place_doc`]을 거르더라도 막는다
#[tauri::command]
pub(crate) fn open_doc(
    path: PathBuf,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Opened, String> {
    if let Err(at) = check_doc(&path, &RealProbe) {
        return Err(format!("{at}의 글은 그 자리에서 열지 않습니다"));
    }
    // 서재의 글과 자료가 앱 밖에서 바뀌었을 수 있다. 바뀐 파일만 다시 읽는다
    spawn_reindex(app);
    let c = clock();
    let mut guard = state.session.lock().map_err(|e| e.to_string())?;
    // 앞의 글의 세션을 먼저 닫는다(저장 못 한 편집이 있으면 저장, 압축). 같은 글을 다시 열 때 새 세션이 그것을 "닫지 못한 세션"으로 보지 않게
    // 닫지 못해도(기록이 깨졌거나 디스크가 참) 다른 글은 열린다. 다음에 그 글을 열 때 닫는다
    if let Some(old) = guard.as_mut()
        && let Err(e) = old.leave(c.now_ms)
    {
        eprintln!("앞의 글의 세션을 닫지 못했습니다: {e}");
    }
    let opened = Session::open_with(&path, |session, text| {
        session.set_reviewing(state.reviewing.load(Ordering::SeqCst));
        session.suggesting = state.suggesting.load(Ordering::SeqCst);
        session.beside = state.beside.load(Ordering::SeqCst);
        Ok(Opened {
            review: session.review_view()?,
            predictions: session.predictions_view()?,
            blocks: session.blocks_view()?,
            lost: session.lost_view()?,
            path: path.display().to_string(),
            title: session.default_title(),
            text,
            purpose: session.purpose_view()?,
            now: with_hold(
                session.now(c)?,
                state.collector.hold(Job::Collect, &today()),
            ),
            cards: session.cards()?,
            chat: session.chat_view(None, c)?,
            damaged: None,
        })
    });
    match opened {
        Ok((session, opened, damaged)) => {
            *guard = Some(session);
            Ok(Opened { damaged, ..opened })
        }
        Err(e) => {
            // 열지 못했으면 앞의 글을 그대로 이어 쓴다
            if let Some(old) = guard.as_mut()
                && let Err(why) = old.begin_session(now_ms())
            {
                eprintln!("앞의 글의 세션을 다시 열지 못했습니다: {why}");
            }
            Err(e)
        }
    }
}

/// 편집을 기록한다. `idle`이면 입력이 멈춘 것이고, 그때만 "지금"을 돌려준다.
/// 멈췄고 보낼 때가 되었으면 차면 보내기를 뒤에서 시작한다
#[tauri::command]
pub(crate) fn record_edits(
    edits: Vec<Edit>,
    idle: bool,
    path: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Status, String> {
    let done = record_and_start(&edits, idle, &path, app, &state);
    if done.is_err() {
        // 편집은 받았는데 뒤의 일이 실패했을 수 있다. 화면은 같은 편집을 다시 보낸다
        let _ = with_doc(&state, &path, |s| {
            s.will_resend(&edits);
            Ok(())
        });
    }
    done
}

/// "자료 찾기" 줄에 자동 수집이 쉬는 까닭을 싣는다
fn with_hold(mut now: Now, hold: Option<String>) -> Now {
    now.next.hold = hold;
    now
}

fn record_and_start(
    edits: &[Edit],
    idle: bool,
    path: &str,
    app: AppHandle,
    state: &AppState,
) -> Result<Status, String> {
    let c = clock();
    let (status, pending, due, review, suggest, beside) = with_doc(state, path, |s| {
        let mut status = s.record(edits, idle.then_some(c))?;
        let mut pending = None;
        if idle {
            let mut hold = state.collector.hold(Job::Collect, &today());
            pending = s.take_collect(c, hold.clone())?;
            if pending.is_some() {
                // 방금 보냈으니 "자료 찾기"은 비운 무게와 대기 시간으로 다시 센다
                status.weight = 0.0;
                status.now = Some(s.now(c)?);
                hold = Some("busy".into());
            }
            status.now = status.now.map(|now| with_hold(now, hold));
        }
        let review = if idle {
            s.take_review(c, state.collector.hold(Job::Review, &today()), false)?
        } else {
            None
        };
        let suggest = if idle {
            s.take_suggest(c, state.collector.hold(Job::Suggest, &today()))?
        } else {
            None
        };
        // 멈추기를 기다리지 않는다: 글쓴이가 쓰는 동안 옆에서 같이 쓴다
        let beside = s.take_beside(c, state.collector.hold(Job::Beside, &today()))?;
        let due = s.take_library_due();
        Ok((status, pending, due, review, suggest, beside))
    })?;
    if let Some(ask) = due {
        spawn_cards(app.clone(), path.into(), ask);
    }
    if let Some(p) = pending {
        spawn_collect(app.clone(), p);
    }
    if let Some(p) = suggest {
        spawn_suggest(app.clone(), p);
    }
    if let Some(p) = beside {
        spawn_beside(app.clone(), p);
    }
    if let Some(r) = review {
        spawn_review(app, r);
    }
    Ok(status)
}

/// 변환(11-4): 형식만 바꾼다. 모델도 네트워크도 쓰지 않는다. `save`면 글 폴더 `변환/`에 쓴다.
/// 조판은 몇 초 걸릴 수 있어 글을 붙들지 않고 따로 돌린다
#[tauri::command]
pub(crate) async fn convert_doc(
    ask: convert::ConvertAsk,
    path: String,
    app: AppHandle,
) -> Result<convert::ConvertView, String> {
    aside(app, move |state| {
        let job = with_doc(&state, &path, |s| s.convert_job(&ask))?;
        let made = job.run()?;
        if !ask.save {
            return Ok(made.view);
        }
        with_doc(&state, &path, |s| s.save_converted(made, now_ms()))
    })
    .await
}

#[tauri::command]
pub(crate) fn convert_start(
    path: String,
    state: State<'_, AppState>,
) -> Result<convert::Start, String> {
    with_doc(&state, &path, |s| s.convert_start())
}

/// 제목과 논문 정보 칸. 고친 뒤 멈추거나 화면을 떠날 때 온다
#[tauri::command]
pub(crate) fn save_paper_info(
    info: convert::PaperInfo,
    path: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    with_doc(&state, &path, |s| s.save_paper_info(&info))
}

#[tauri::command]
pub(crate) fn list_cards(state: State<'_, AppState>) -> Result<Vec<Card>, String> {
    with_session(&state, |s| s.cards())
}

/// 카드를 치우거나 되돌리고, 다시 그릴 "모은 것"과 "미리 찾아 둔 자료"을 준다
#[tauri::command]
pub(crate) fn set_card_off(
    card: String,
    off: bool,
    state: State<'_, AppState>,
) -> Result<(Vec<Card>, PredictView), String> {
    with_session(&state, |s| {
        s.set_card_off(&card, off, now_ms())?;
        Ok((s.cards()?, s.predictions_view()?))
    })
}

/// 카드의 `index`번째(0부터) 출처를 브라우저로 연다
#[tauri::command]
pub(crate) async fn open_source(card: String, index: usize, app: AppHandle) -> Result<(), String> {
    aside(app, move |state| {
        let address = with_session(&state, |s| s.source_address(&card, index))?;
        crate::open::browse(&address)
    })
    .await
}

/// 카드의 `index`번째 출처를 커서가 있는 문장에 달려면 본문에 넣을 것
#[tauri::command]
pub(crate) fn cite(
    card: String,
    index: usize,
    cursor: usize,
    path: String,
    state: State<'_, AppState>,
) -> Result<Cited, String> {
    with_doc(&state, &path, |s| s.cite(&card, index, cursor))
}

/// 화면에 보인 검색어로 브라우저에 검색 결과를 연다. 사용자가 누를 때만 부른다
#[tauri::command]
pub(crate) async fn search_web(words: String, app: AppHandle) -> Result<(), String> {
    aside(app, move |_| crate::open::search(&words)).await
}

#[tauri::command]
pub(crate) fn save_purpose(
    kind: PurposeKind,
    fields: Vec<(String, String)>,
    state: State<'_, AppState>,
) -> Result<PurposeSaved, String> {
    with_session(&state, |s| {
        let (purpose, mut status) = s.save_purpose(kind, &fields, clock())?;
        let hold = state.collector.hold(Job::Collect, &today());
        status.now = status.now.map(|now| with_hold(now, hold));
        Ok(PurposeSaved { purpose, status })
    })
}

#[tauri::command]
pub(crate) fn resync(
    text: String,
    path: String,
    state: State<'_, AppState>,
) -> Result<Status, String> {
    with_doc(&state, &path, |s| Ok(s.resync(&text)))
}

/// 잃은 글로 바꾼다. 화면은 이어서 글을 다시 연다. 커서를 둘 자리를 돌려준다
#[tauri::command]
pub(crate) fn restore_lost(path: String, state: State<'_, AppState>) -> Result<usize, String> {
    with_doc(&state, &path, |s| s.restore_lost(now_ms()))
}

#[tauri::command]
pub(crate) fn drop_lost(path: String, state: State<'_, AppState>) -> Result<(), String> {
    with_doc(&state, &path, |s| s.drop_lost(now_ms()))
}

#[tauri::command]
pub(crate) fn save_doc(
    text: String,
    path: String,
    state: State<'_, AppState>,
) -> Result<Status, String> {
    with_doc(&state, &path, |s| s.save(&text, now_ms()))
}
