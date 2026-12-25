//! 닫기: 창을 닫거나 앱을 끌 때 화면에 저장을 부탁하고, 화면이 답하지 않으면 앱이 대신 저장한다.

use std::sync::atomic::Ordering;
use std::time::Duration;

use serde::Serialize;
use tauri::menu::{Menu, MenuItem};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};
use tauri_plugin_dialog::{
    DialogExt, MessageDialogButtons, MessageDialogKind, MessageDialogResult,
};

use crate::session::now_ms;
use crate::state::AppState;

/// 화면이 닫기 물음에 답하지 않으면 이만큼 기다린 뒤 앱이 대신 저장하고 닫는다
const CLOSE_WAIT: Duration = Duration::from_secs(5);

/// 종료 메뉴의 이름표
pub(crate) const QUIT: &str = "quit";

/// 맥의 메뉴 막대. 기본 메뉴의 '종료'는 앱에 묻지 않고 바로 끝내서(`ExitRequested`가 오지 않는다) 방금 쓴 글을 잃는다.
/// 그것만 우리 것으로 바꿔 창 닫기와 같은 길([`begin_close`])로 보낸다
pub(crate) fn menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let menu = Menu::default(app)?;
    // 맥에서 첫 메뉴는 앱 메뉴이고, 그 마지막이 '종료'다
    if let Some(first) = menu.items()?.first().and_then(|m| m.as_submenu())
        && let Some(last) = first.items()?.len().checked_sub(1)
    {
        first.remove_at(last)?;
        first.append(&MenuItem::with_id(
            app,
            QUIT,
            "여백 종료",
            true,
            Some("CmdOrCtrl+Q"),
        )?)?;
    }
    Ok(menu)
}

/// 창을 닫거나 앱을 끄려 한다. 바로 닫지 않고 화면에 저장을 부탁한다(`close-requested`).
/// 화면이 받았다고 하면(`close_ack`) 화면이 저장하고 `close_now`나 `close_cancel`로 답한다.
/// 받지도 않으면(화면이 멈춤) 앱이 든 본문 사본으로 저장하고 닫는다
pub(crate) fn begin_close(app: &AppHandle) {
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

/// 저장하지 못한 글을 어떻게 할지
#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Unsaved {
    /// 다시 저장해 본다
    Retry,
    /// 저장하지 않고 떠난다
    Leave,
    /// 떠나지 않는다
    Stay,
}

/// 글을 저장하지 못했다. 닫거나(`closing`) 다른 글을 열려면 어떻게 할지 묻는다.
/// 화면의 `confirm()`은 대화상자 플러그인이 약속(Promise)으로 바꿔 놓아 늘 참이 되고, 화면에 권한도 없다. 그래서 앱이 묻는다.
/// 치던 Enter(첫 단추)나 Esc(셋째 단추)로 글을 버리지 않게 "저장하지 않고"는 가운데에 둔다
#[tauri::command]
pub(crate) async fn ask_unsaved(closing: bool, window: WebviewWindow) -> Unsaved {
    const RETRY: &str = "다시 저장";
    let (what, leave) = if closing {
        ("닫으면", "저장하지 않고 닫기")
    } else {
        ("다른 글을 열면", "저장하지 않고 열기")
    };
    let dialog = window
        .dialog()
        .message(format!(
            "글을 저장하지 못했습니다. 지금 {what} 저장하지 못한 글을 잃습니다."
        ))
        .title("여백")
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::YesNoCancelCustom(
            RETRY.into(),
            leave.into(),
            "계속 쓰기".into(),
        ))
        .parent(&window);
    match tauri::async_runtime::spawn_blocking(move || dialog.blocking_show_with_result()).await {
        Ok(MessageDialogResult::Custom(b)) if b == RETRY => Unsaved::Retry,
        Ok(MessageDialogResult::Custom(b)) if b == leave => Unsaved::Leave,
        _ => Unsaved::Stay,
    }
}

/// 화면이 닫기 물음을 받았다
#[tauri::command]
pub(crate) fn close_ack(state: State<'_, AppState>) {
    state.close_acked.store(true, Ordering::SeqCst);
}

/// 화면이 저장을 마쳤다(또는 사용자가 저장하지 않고 닫기로 했다)
#[tauri::command]
pub(crate) fn close_now(app: AppHandle) {
    exit_now(&app);
}

/// 사용자가 닫기를 그만뒀다(저장하지 못해 물었더니 "취소")
#[tauri::command]
pub(crate) fn close_cancel(state: State<'_, AppState>) {
    state.closing.store(0, Ordering::SeqCst);
}
