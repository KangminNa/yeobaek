//! 저절로 하는 일: 수집, 검토, 추천([`spawn_job`])과 계속 가져오기. 켜고 끄는 명령과 결과를 보는 명령도 여기 있다.
//! 세션 잠금 밖에서 돌고, 끝나면 화면에 알린다(`collected`, `reviewed`, `suggested`).

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};
use yeobaek_brain::{BrainError, DropKind};

use crate::collect::Job;
use crate::commands::library::{current_library, try_search};
use crate::predict::PredictView;
use crate::review::{PendingReview, ReviewView};
use crate::session::{Pending, now_ms};
use crate::spent::{Work, tally};
use crate::state::{AppState, clock, today, with_same, with_session};
use crate::{beside, library, suggest};

/// 수집이 끝났다는 알림. 화면은 입력이 멈춰 있을 때만 "모은 것"을 다시 그린다
#[derive(Clone, Serialize)]
pub(crate) struct CollectedNote {
    added: usize,
    /// 버린 카드의 까닭과 수, 많은 것부터(수집만). 주소와 글은 싣지 않는다
    dropped: Vec<(DropKind, usize)>,
    /// 사용자가 알아야 할 실패(연결 끊김 등). 버린 카드는 `dropped`에 센다
    error: Option<String>,
    /// 어느 글의 일이었나. 그사이 다른 글을 열었으면 화면은 결과를 말하지 않는다. 새 글(RSS)이나 서재에서 만든 카드면 비어 있다
    path: Option<PathBuf>,
    /// 자동 수집이 지금 쉬는 까닭("자료 찾기" 줄)
    hold: Option<String>,
}

/// 때가 된 자료원에서 새 글을 가져온다. 새 글이 있으면 지금 글과 견주어 카드로 만들고 화면에 알린다
pub(crate) fn poll_feeds(app: &AppHandle) {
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
    tell_cards(app, added.unwrap_or(0));
}

/// 모델 없이 만든 카드(계속 가져오기, 서재)가 있으면 화면에 알린다
fn tell_cards(app: &AppHandle, added: usize) {
    if added == 0 {
        return;
    }
    let state = app.state::<AppState>();
    let note = CollectedNote {
        added,
        dropped: vec![],
        error: None,
        path: None,
        hold: state.collector.hold(Job::Collect, &today()),
    };
    let _ = app.emit("collected", note);
}

/// 추천 칸에 보일 것. `shown`은 화면이 보고 있는 묶음. 저절로 하는 추천이 지금 도는지, 켜 두었는데 쉬면 왜인지도 붙인다
#[tauri::command]
pub(crate) fn suggest_view(
    shown: Option<i64>,
    state: State<'_, AppState>,
) -> Result<suggest::SuggestView, String> {
    let mut view = with_session(&state, |s| s.suggest_view(shown))?;
    let on = state.suggesting.load(Ordering::SeqCst);
    match state.collector.hold(Job::Suggest, &today()) {
        Some(why) if why == "busy" => view.running = true,
        Some(why) if on && why == "over_budget" => {
            view.resting =
                Some("오늘 자동 추천에 쓸 양을 다 썼습니다. 직접 누르면 받을 수 있습니다.".into());
        }
        Some(why) if on => view.resting = Some(why.trim_start_matches("stopped: ").to_string()),
        _ => {}
    }
    Ok(view)
}

#[tauri::command]
pub(crate) fn dismiss_suggestion(
    event: i64,
    index: usize,
    off: bool,
    state: State<'_, AppState>,
) -> Result<(), String> {
    with_session(&state, |s| {
        s.dismiss_suggestion((event, index), off, now_ms())
    })
}

/// "멈추면 저절로"를 켜고 끈다. 켜도 바로 부르지 않고 다음 멈춤을 기다린다
#[tauri::command]
pub(crate) fn set_suggesting(on: bool, state: State<'_, AppState>) -> Result<(), String> {
    state.suggesting.store(on, Ordering::SeqCst);
    if let Some(s) = state.session.lock().map_err(|e| e.to_string())?.as_mut() {
        s.suggesting = on;
    }
    Ok(())
}

pub(crate) fn spawn_suggest(app: AppHandle, p: suggest::PendingSuggest) {
    let caller = app.clone();
    spawn_job(app, Job::Suggest, p.path.clone(), move |state| {
        let result = tally(&caller, &p.path, Work::Suggest, true, |t| {
            state.collector.suggest(&p.req, &today(), t)
        });
        let added = with_same(state, &p.path, "추천을", |s| {
            s.finish_suggest(&p, &result, now_ms())
        });
        (added.unwrap_or(0), vec![], result.err())
    });
}

/// 같이 쓰는 칸에 보일 것. 지금 쓰는 중인지, 켜 두었는데 쉬면 왜인지도 붙인다
#[tauri::command]
pub(crate) fn beside_view(state: State<'_, AppState>) -> Result<beside::BesideView, String> {
    let mut view = with_session(&state, |s| s.beside_view())?;
    match state.collector.hold(Job::Beside, &today()) {
        Some(why) if why == "busy" => view.running = true,
        Some(why) if why == "over_budget" => {
            view.resting = Some("오늘 자동으로 쓸 양을 다 썼습니다. 내일 다시 이어 씁니다.".into());
        }
        Some(why) => view.resting = Some(why.trim_start_matches("stopped: ").to_string()),
        None => {}
    }
    Ok(view)
}

/// 같이 쓰기를 켜고 끈다. 켜면 기다리지 않고 바로 쓰기 시작한다
#[tauri::command]
pub(crate) fn set_beside(
    on: bool,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state.beside.store(on, Ordering::SeqCst);
    if let Some(s) = state.session.lock().map_err(|e| e.to_string())?.as_mut() {
        s.beside = on;
    }
    start_beside(app, &state)
}

/// 새로 쓰기: AI가 쓴 것을 치우고 첫머리부터
#[tauri::command]
pub(crate) fn clear_beside(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    with_session(&state, |s| s.clear_beside(now_ms()))?;
    start_beside(app, &state)
}

/// 때가 되었으면 한 문단을 쓰게 한다. 열린 글이 없으면 하지 않는다
fn start_beside(app: AppHandle, state: &AppState) -> Result<(), String> {
    let hold = state.collector.hold(Job::Beside, &today());
    let mut guard = state.session.lock().map_err(|e| e.to_string())?;
    let pending = match guard.as_mut() {
        Some(s) => s.take_beside(clock(), hold)?,
        None => None,
    };
    drop(guard);
    if let Some(p) = pending {
        spawn_beside(app, p);
    }
    Ok(())
}

/// 쓰는 중인 글. 확인 전이라 화면에만 보인다
#[derive(Clone, Serialize)]
struct LiveNote<'a> {
    path: &'a Path,
    text: &'a str,
}

/// 쓰는 중인 글을 화면에 이보다 자주 보내지 않는다
const LIVE_GAP: Duration = Duration::from_millis(60);

pub(crate) fn spawn_beside(app: AppHandle, p: beside::PendingBeside) {
    let caller = app.clone();
    spawn_job(app, Job::Beside, p.path.clone(), move |state| {
        let mut told: Option<Instant> = None;
        let mut tell = |text: &str| {
            if told.is_none_or(|t| t.elapsed() >= LIVE_GAP) {
                told = Some(Instant::now());
                let path = &p.path;
                let _ = caller.emit("beside_live", LiveNote { path, text });
            }
        };
        let result = tally(&caller, &p.path, Work::Beside, true, |t| {
            state.collector.beside(&p.req, &today(), &mut tell, t)
        });
        let added = with_same(state, &p.path, "같이 쓴 글을", |s| {
            s.finish_beside(&p, &result, now_ms())
        })
        .inspect_err(|e| eprintln!("{e}"));
        (added.unwrap_or(0), vec![], result.err())
    });
}

/// 검토 보기를 켜고 끈다. 켜면 바로 한 번 검토한다(쉬는 시간을 보지 않는다)
#[tauri::command]
pub(crate) fn set_review(
    on: bool,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ReviewView, String> {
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
    let pending = s.take_review(clock(), state.collector.hold(Job::Review, &today()), true)?;
    let view = s.review_view()?;
    drop(guard);
    if let Some(r) = pending {
        spawn_review(app, r);
    }
    Ok(view)
}

#[tauri::command]
pub(crate) fn review_view(state: State<'_, AppState>) -> Result<ReviewView, String> {
    with_session(&state, |s| s.review_view())
}

pub(crate) fn spawn_review(app: AppHandle, p: PendingReview) {
    let caller = app.clone();
    spawn_job(app, Job::Review, p.path.clone(), move |state| {
        let result = tally(&caller, &p.path, Work::Review, true, |t| {
            state.collector.review(&p.req, &today(), t)
        });
        let added = with_same(state, &p.path, "검토를", |s| {
            s.add_review(&p, &result, now_ms())
        })
        .inspect_err(|e| eprintln!("{e}"));
        (added.unwrap_or(0), vec![], result.err())
    });
}

pub(crate) fn spawn_collect(app: AppHandle, p: Pending) {
    let caller = app.clone();
    spawn_job(app, Job::Collect, p.path.clone(), move |state| {
        let result = tally(&caller, &p.path, Work::Collect, true, |t| {
            state.collector.run(&p, &today(), t)
        });
        let (mut got, due) = with_same(state, &p.path, "카드를", |s| {
            let got = s.add_gathered(&p, &result, now_ms())?;
            Ok((got, s.take_predicted_due()))
        })
        .inspect_err(|e| eprintln!("{e}"))
        .unwrap_or_default();
        // 새로 예측한 주제는 서재에서도 모델 없이 찾아 그 예측에 묶는다(색인이 바쁘면 건너뛴다)
        for ask in &due {
            got.added += add_from_library(state, &p.path, ask).unwrap_or(0);
        }
        (got.added, got.dropped, result.err())
    });
}

/// 저절로 하는 일 하나를 잠금 밖에서 돌리고 끝나면 화면에 알린다. 같은 일이 이미 돌고 있으면 하지 않는다.
/// `f`는 두뇌를 부른 뒤 세션을 다시 잠가 결과를 넣고, 더해진 수, 버린 까닭, 실패를 돌려준다
fn spawn_job(
    app: AppHandle,
    job: Job,
    path: PathBuf,
    f: impl FnOnce(&AppState) -> (usize, Vec<(DropKind, usize)>, Option<BrainError>) + Send + 'static,
) {
    if !app.state::<AppState>().collector.start(job) {
        return;
    }
    std::thread::spawn(move || {
        let state = app.state::<AppState>();
        let (added, dropped, error) = f(&state);
        state.collector.finish(job);
        let (event, name) = match job {
            Job::Collect => ("collected", "자동 수집"),
            Job::Review => ("reviewed", "검토"),
            Job::Suggest => ("suggested", "쓸거리 추천"),
            Job::Beside => ("beside", "같이 쓰기"),
        };
        let error = error.map(|e| format!("{name}: {e}"));
        let note = CollectedNote {
            added,
            dropped,
            error,
            path: Some(path),
            hold: state.collector.hold(Job::Collect, &today()),
        };
        let _ = app.emit(event, note);
    });
}

/// 차면 보내기 때 서재와 모아 둔 새 글에서 모델 없이 카드를 만든다. 서재 찾기가 오래 걸릴 수 있어 뒤에서 하고,
/// 더한 것이 있으면 화면에 알린다
pub(crate) fn spawn_cards(app: AppHandle, path: PathBuf, ask: library::LibraryAsk) {
    std::thread::spawn(move || {
        let state = app.state::<AppState>();
        let mut added = add_from_library(&state, &path, &ask)
            .inspect_err(|e| eprintln!("{e}"))
            .unwrap_or(0);
        let found = state
            .feeds
            .matching(&yeobaek_brain::sources::shared(), &ask.terms);
        if !found.is_empty() {
            added += with_same(&state, &path, "새 글을", |s| {
                s.add_feed_cards(&ask, &found, now_ms())
            })
            .inspect_err(|e| eprintln!("{e}"))
            .unwrap_or(0);
        }
        tell_cards(&app, added);
    });
}

/// 카드를 만들 때 색인을 기다리는 시간. 뒤에서 도는 일이라 넉넉히
const CARD_WAIT: Duration = Duration::from_secs(5);

/// 서재에서 모델 없이 찾아 카드로 만든다. 만든 수를 돌려준다. 색인이 오래 바쁘면(훑는 중) 이번은 건너뛴다
pub(crate) fn add_from_library(
    state: &AppState,
    path: &Path,
    ask: &library::LibraryAsk,
) -> Result<usize, String> {
    let Some(lib) = current_library(state) else {
        return Ok(0);
    };
    let exclude = lib.locator(path);
    let words = ask.terms.join(" ");
    match try_search(
        state,
        CARD_WAIT,
        &words,
        library::CARD_SEARCH,
        exclude.as_deref(),
    ) {
        Some(hits) if !hits.is_empty() => with_same(state, path, "서재 카드를", |s| {
            s.add_library_cards(ask, &hits, now_ms())
        }),
        _ => Ok(0),
    }
}

/// 패널 "미리 찾아 둔 자료"
#[tauri::command]
pub(crate) fn predictions_view(state: State<'_, AppState>) -> Result<PredictView, String> {
    with_session(&state, |s| s.predictions_view())
}
