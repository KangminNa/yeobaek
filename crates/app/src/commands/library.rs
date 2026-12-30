//! 서재 명령: 찾기, 자료 넣기, 새 글. 색인을 빌리고 뒤에서 다시 훑는 일도 여기서 한다.

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};
use yeobaek_library::search::{Added, Hit, Reindexed};
use yeobaek_library::{Index, Library};

use crate::session::now_ms;
use crate::state::{AppState, aside, lock_within};
use crate::{library, setup};

/// 색인을 (처음이면 열어서) 빌린다
pub(crate) fn with_index<T>(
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

pub(crate) fn current_library(state: &AppState) -> Option<Library> {
    state.library.lock().ok()?.clone()
}

/// 서재에서 찾는다. 색인이 `wait`보다 오래 바쁘면(훑는 중) `None`. 창의 스레드에서 부르지 않는다
pub(crate) fn try_search(
    state: &AppState,
    wait: Duration,
    query: &str,
    limit: usize,
    exclude: Option<&str>,
) -> Option<Vec<Hit>> {
    let mut guard = lock_within(&state.index, wait)?;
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

/// 맥락을 만들 때 색인을 기다리는 시간. 다른 찾기 하나가 끝날 만큼
const CONTEXT_WAIT: Duration = Duration::from_millis(300);

/// 쓰는 곳 문단으로 서재를 찾아 세션 맥락에 넣는다. 색인이 바쁘면 지난 결과를 그대로 둔다
pub(crate) fn refresh_library(state: &AppState, cursor: Option<usize>) {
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
    let Some(hits) = try_search(
        state,
        CONTEXT_WAIT,
        &query,
        library::CONTEXT_HITS,
        exclude.as_deref(),
    ) else {
        return;
    };
    if let Ok(mut g) = state.session.lock()
        && let Some(s) = g.as_mut().filter(|s| s.path() == path)
    {
        s.set_library(hits);
    }
}

/// 서재를 뒤에서 다시 훑는다(바뀐 파일만 읽는다). 끝나면 화면에 알린다
pub(crate) fn spawn_reindex(app: AppHandle) {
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
pub(crate) struct MaterialsAdded {
    added: Vec<Added>,
    failed: Vec<String>,
    indexed: Reindexed,
}

/// 밖의 파일을 서재 `자료/`로 복사해 들이고 색인한다. 원본은 건드리지 않는다
#[tauri::command]
pub(crate) async fn add_materials(
    paths: Vec<PathBuf>,
    app: AppHandle,
) -> Result<MaterialsAdded, String> {
    aside(app, move |state| {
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
}

/// 패널의 서재 찾기. 지금 쓰는 글은 뺀다
#[tauri::command]
pub(crate) async fn search_library(query: String, app: AppHandle) -> Result<Vec<Hit>, String> {
    aside(app, move |state| {
        let lib = current_library(&state).ok_or("서재를 먼저 골라 주세요")?;
        let exclude = current_locator(&lib, &state);
        with_index(&state, |idx| Ok(idx.search(&query, 20, exclude.as_deref())))
    })
    .await
}

/// 서재에 새 글을 만든다. 경로를 돌려주면 화면이 연다
#[tauri::command]
pub(crate) fn new_doc(title: String, state: State<'_, AppState>) -> Result<String, String> {
    let lib = state.library.lock().map_err(|e| e.to_string())?;
    let lib = lib.as_ref().ok_or("서재를 먼저 골라 주세요")?;
    lib.new_doc(&title).map(|p| p.display().to_string())
}

/// 글 목록의 한 줄
#[derive(Serialize)]
pub(crate) struct DocRow {
    path: String,
    title: String,
    /// 마지막으로 고친 때
    at: u64,
}

/// 서재의 글, 최근에 고친 것부터
#[tauri::command]
pub(crate) fn list_docs(state: State<'_, AppState>) -> Vec<DocRow> {
    let docs = current_library(&state)
        .map(|l| l.docs())
        .unwrap_or_default();
    let row = |p: std::path::PathBuf| {
        let at = p.metadata().and_then(|m| m.modified()).ok();
        let at = at.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
        DocRow {
            title: p
                .parent()
                .and_then(|d| d.file_name())
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            path: p.display().to_string(),
            at: at.map_or(0, |d| d.as_millis() as u64),
        }
    };
    docs.into_iter().map(row).collect()
}
