//! 사용자가 눌러서 두뇌를 부르는 명령: 묻기, 써줘, 글만 읽기, 추천받기와 추천 글 다시 쓰기. 하루 한도에 걸지 않는다.
//! 세션 잠금 밖에서 부르고, 그사이 다른 글을 열었으면 답을 버린다.

use tauri::{AppHandle, State};

use crate::commands::library::refresh_library;
use crate::reading;
use crate::session::{Session, now_ms};
use crate::spent::{SpentView, Work, tally};
use crate::state::{AppState, aside, clock, with_same, with_session};
use crate::suggest::PendingSuggest;
use crate::talk::{ChatView, ContextItem, Turn};
use crate::write::{MakeAsk, Preview};

/// 대화창: 지난 대화, 지난번 작업, 지금 들어갈 맥락 항목. `cursor`는 편집기 위치(UTF-16)
#[tauri::command]
pub(crate) async fn chat_view(cursor: Option<usize>, app: AppHandle) -> Result<ChatView, String> {
    aside(app, move |state| {
        refresh_library(&state, cursor);
        with_session(&state, |s| s.chat_view(cursor, clock()))
    })
    .await
}

/// 묻는다. 두뇌는 몇 초 걸리므로 화면을 막지 않게 따로 돈다. `exclude`는 칸에서 뺀 맥락 항목
#[tauri::command]
pub(crate) async fn ask(
    question: String,
    cursor: Option<usize>,
    exclude: Vec<String>,
    app: AppHandle,
) -> Result<Turn, String> {
    let caller = app.clone();
    aside(app, move |state| {
        refresh_library(&state, cursor);
        let (asking, path) = with_session(&state, |s| {
            Ok((
                s.begin_ask(&question, cursor, &exclude, clock())?,
                s.path().to_path_buf(),
            ))
        })?;
        let result = tally(&caller, &path, Work::Chat, false, |t| {
            state.chat.ask(&asking.req, t)
        });
        with_same(&state, &path, "답을", |s| {
            s.finish_ask(&asking, &result, now_ms())
        })
    })
    .await
}

/// 써줘 칸 아래 맥락 항목. `selection`은 고칠 글(편집기 위치 [from, to))
#[tauri::command]
pub(crate) async fn write_context(
    cursor: Option<usize>,
    selection: Option<[usize; 2]>,
    app: AppHandle,
) -> Result<Vec<ContextItem>, String> {
    aside(app, move |state| {
        refresh_library(&state, cursor);
        with_session(&state, |s| s.write_context(cursor, selection, clock()))
    })
    .await
}

/// 써줘. 미리보기만 돌려준다. 본문에 넣는 것은 화면이 넣기를 누를 때(편집으로) 한다
#[tauri::command]
pub(crate) async fn make(
    instruction: String,
    cursor: Option<usize>,
    selection: Option<[usize; 2]>,
    previous: Option<i64>,
    exclude: Vec<String>,
    research: bool,
    app: AppHandle,
) -> Result<Preview, String> {
    let caller = app.clone();
    aside(app, move |state| {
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
        let result = tally(&caller, &path, Work::Make, false, |t| {
            state.writer.make(&making.req, t)
        });
        with_same(&state, &path, "미리보기를", |s| {
            s.finish_make(&making, &result, now_ms())
        })
    })
    .await
}

/// 글만 읽기(11-2): 맥락 없는 모델이 본문만 읽는다. 사용자가 부를 때만
#[tauri::command]
pub(crate) async fn read_draft(app: AppHandle) -> Result<reading::ReadingView, String> {
    let caller = app.clone();
    aside(app, move |state| {
        let (pending, path) = with_session(&state, |s| {
            Ok((s.begin_reading(now_ms())?, s.path().to_path_buf()))
        })?;
        let result = tally(&caller, &path, Work::Read, false, |t| {
            state.chat.read(&pending.req, t)
        });
        with_same(&state, &path, "읽기를", |s| {
            s.finish_reading(&pending, &result, now_ms())
        })
    })
    .await
}

#[tauri::command]
pub(crate) fn reading_view(state: State<'_, AppState>) -> Result<reading::ReadingView, String> {
    with_session(&state, |s| s.reading_view())
}

/// 쓸거리 추천과 그 글을 받는다. 사용자가 눌렀을 때. 써줘 두뇌로 부르고 하루 한도에 걸지 않는다
#[tauri::command]
pub(crate) async fn suggest_now(cursor: Option<usize>, app: AppHandle) -> Result<(), String> {
    suggest_with(app, cursor, move |s| {
        s.begin_suggest(cursor, clock(), false)
    })
    .await
}

/// 추천 하나의 글을 다시 쓴다. `version`은 보고 있던 글, `ask`는 어떻게 고칠지 적은 말(비었으면 다르게)
#[tauri::command]
pub(crate) async fn rewrite_suggestion(
    event: i64,
    index: usize,
    version: usize,
    ask: String,
    cursor: Option<usize>,
    app: AppHandle,
) -> Result<(), String> {
    suggest_with(app, cursor, move |s| {
        s.begin_rewrite((event, index, version), &ask, cursor, clock())
    })
    .await
}

async fn suggest_with(
    app: AppHandle,
    cursor: Option<usize>,
    begin: impl FnOnce(&mut Session) -> Result<PendingSuggest, String> + Send + 'static,
) -> Result<(), String> {
    let caller = app.clone();
    aside(app, move |state| {
        refresh_library(&state, cursor);
        let pending = with_session(&state, begin)?;
        let result = tally(&caller, &pending.path, Work::Suggest, false, |t| {
            state.suggester.suggest(&pending.req, t)
        });
        let count = with_same(&state, &pending.path, "추천을", |s| {
            s.finish_suggest(&pending, &result, now_ms())
        })?;
        match count {
            0 => Err("이번에는 쓸 만한 추천이 나오지 않았습니다".into()),
            _ => Ok(()),
        }
    })
    .await
}

/// 정보 칸 "이 글에 쓴 토큰"
#[tauri::command]
pub(crate) fn spent_view(state: State<'_, AppState>) -> Result<SpentView, String> {
    with_session(&state, |s| s.spent_view())
}
