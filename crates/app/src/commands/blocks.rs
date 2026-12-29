//! 블록 명령: 만들기, 고치기, 비교, 카드로 만들기, 버전, 캡션.

use tauri::{AppHandle, State};
use yeobaek_brain::BrainError;
use yeobaek_brain::proxy::{Routed, UsageSink, counted};

use crate::block;
use crate::block::BlockView;
use crate::commands::library::refresh_library;
use crate::session::now_ms;
use crate::spent::{Work, tally};
use crate::state::{AppState, aside, clock, with_same, with_session};

/// 빈 블록을 만든다(`chart`, `table`, `quote`). 화면은 받은 번호로 그 자리에 자리 줄을 넣고 [`make_block`]을 부른다
#[tauri::command]
pub(crate) fn new_block(kind: String, state: State<'_, AppState>) -> Result<i64, String> {
    let kind = yeobaek_brain::block::BlockKind::parse(&kind)
        .ok_or_else(|| format!("모르는 블록입니다: {kind}"))?;
    with_session(&state, |s| s.new_block(kind, now_ms()))
}

/// 고른 모델 하나로 블록을 만든다(블록마다 모델 고르기, 비교, 사진). 그 회사 연결을 이번에만 만든다
fn block_with(
    model: &str,
    req: &yeobaek_brain::block::BlockRequest,
    sink: &mut dyn UsageSink,
) -> Result<Routed<yeobaek_brain::block::Checked>, BrainError> {
    let mut brain = yeobaek_brain::proxy::ModelRef::parse(model)?.connect()?;
    let run = |b: &mut dyn yeobaek_brain::Brain| yeobaek_brain::make_block(b, req);
    counted(brain.as_mut(), sink, |a| a.usage, run)
}

/// 블록을 만들거나 고친다(새 버전). 쓰는 동안 뒤에서 돈다. 근거 확인을 지난 것만 버전이 된다.
/// `model`을 주면 그 모델로(없으면 써줘 모델, 사진은 사진 모델), `compare`면 지금 버전을 두고 비교 후보로 만든다
#[tauri::command]
pub(crate) async fn make_block(
    id: i64,
    instruction: String,
    cursor: Option<usize>,
    exclude: Vec<String>,
    model: Option<String>,
    compare: Option<bool>,
    app: AppHandle,
) -> Result<BlockView, String> {
    let compare = compare.unwrap_or(false);
    let caller = app.clone();
    aside(app, move |state| {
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
            Ok(m) => tally(&caller, &path, Work::Block, false, |t| match m {
                Some(m) => block_with(&m, &blocking.req, t),
                None => state.writer.block(&blocking.req, t),
            }),
            Err(e) => Err(e),
        };
        with_same(&state, &path, "블록을", |s| {
            s.finish_block(&blocking, &result, now_ms(), compare)
        })
    })
    .await
}

/// 카드를 끌어다 놓은 블록(11-3). 인용은 모델 없이 카드의 구절 그대로, 표·도표는 그 카드의 구절만 근거로
/// 블록 모델이 숫자를 옮기고 제목은 비운다(캡션은 사용자가 쓴다)
#[tauri::command]
pub(crate) async fn card_block(id: i64, card: String, app: AppHandle) -> Result<BlockView, String> {
    let caller = app.clone();
    aside(app, move |state| {
        let (blocking, path) = with_session(&state, |s| {
            Ok((
                s.begin_card_block(id, &card, clock())?,
                s.path().to_path_buf(),
            ))
        })?;
        if blocking.req.kind == yeobaek_brain::block::BlockKind::Quote {
            return with_same(&state, &path, "블록을", |s| {
                s.finish_card_quote(&blocking, now_ms())
            });
        }
        let mut result = tally(&caller, &path, Work::Block, false, |t| {
            state.writer.block(&blocking.req, t)
        });
        block::without_title(&mut result);
        with_same(&state, &path, "블록을", |s| {
            s.finish_block(&blocking, &result, now_ms(), false)
        })
    })
    .await
}

#[tauri::command]
pub(crate) fn block_view(id: i64, state: State<'_, AppState>) -> Result<BlockView, String> {
    with_session(&state, |s| s.block_view(id))
}

/// 이전 버전으로 돌아가기
#[tauri::command]
pub(crate) fn set_block_version(
    id: i64,
    version: i64,
    state: State<'_, AppState>,
) -> Result<BlockView, String> {
    with_session(&state, |s| s.set_block_version(id, version, now_ms()))
}

#[tauri::command]
pub(crate) fn set_block_caption(
    id: i64,
    caption: String,
    state: State<'_, AppState>,
) -> Result<BlockView, String> {
    with_session(&state, |s| s.set_block_caption(id, &caption))
}
