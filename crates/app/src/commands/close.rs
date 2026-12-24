//! 닫기: 창을 닫거나 앱을 끌 때 화면에 저장을 부탁하고, 화면이 답하지 않으면 앱이 대신 저장한다.

use std::sync::atomic::Ordering;
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager, State};

use crate::session::now_ms;
use crate::state::AppState;

/// 화면이 닫기 물음에 답하지 않으면 이만큼 기다린 뒤 앱이 대신 저장하고 닫는다
const CLOSE_WAIT: Duration = Duration::from_secs(5);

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
