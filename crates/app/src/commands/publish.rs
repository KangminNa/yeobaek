//! 발행 명령. 저장소 주소와 이름은 설정에, 이 글이 어느 쪽인지는 글의 기록에 있다. 화면은 주소를 보내지 않는다.

use tauri::AppHandle;
use yeobaek_brain::config::{self, Change, Publish};

use crate::publish::git::Repo;
use crate::publish::{
    self, Pick, PublishAsk, PublishPreview, PublishView, address, connect, folder, take_down,
};
use crate::session::now_ms;
use crate::state::{AppState, aside, config_path, today, with_doc};

fn view(state: &AppState, path: &str) -> Result<PublishView, String> {
    let set = state.config()?.publish;
    let start = with_doc(state, path, |s| s.publish_start(&set))?;
    publish::view(start, &set, &config::data_dir()?)
}

fn keep(state: &AppState, set: Publish) -> Result<(), String> {
    let config = config::update_at(&config_path()?, &[Change::Publish(set)])?;
    // 두뇌는 다시 잇지 않는다
    state.config.lock().map_err(|e| e.to_string())?.publish = config.publish;
    Ok(())
}

#[tauri::command]
pub(crate) async fn publish_view(path: String, app: AppHandle) -> Result<PublishView, String> {
    aside(app, move |state| view(&state, &path)).await
}

/// 저장소와 이름, 후원 주소를 정한다. 저장소에 닿는지 보고 나서 적는다
#[tauri::command]
pub(crate) async fn publish_setup(
    repo: String,
    name: String,
    author: String,
    support: String,
    path: String,
    app: AppHandle,
) -> Result<PublishView, String> {
    aside(app, move |state| {
        let mut set = publish::tidy(&Publish {
            repo,
            name,
            author,
            support,
            ..state.config()?.publish
        })?;
        let repo = Repo::parse(&set.repo)?;
        set.support = connect(&set, &repo, &folder(&config::data_dir()?, &repo))?;
        keep(&state, set)?;
        view(&state, &path)
    })
    .await
}

/// 올릴 모습을 만든다. 네트워크로 나가는 것이 없다
#[tauri::command]
pub(crate) async fn publish_preview(
    ask: PublishAsk,
    path: String,
    app: AppHandle,
) -> Result<PublishPreview, String> {
    aside(app, move |state| {
        let set = state.config()?.publish;
        let work = with_doc(&state, &path, |s| s.publish_work(&ask, &set))?;
        let draft = work.run(now_ms())?;
        Ok(draft.preview(&set, &config::data_dir()?, &today()))
    })
    .await
}

/// 올린다. 몇 초에서 몇 분 걸릴 수 있어 글을 붙들지 않고 따로 돈다
#[tauri::command]
pub(crate) async fn publish_doc(
    ask: PublishAsk,
    path: String,
    app: AppHandle,
) -> Result<PublishView, String> {
    aside(app, move |state| {
        let mut set = state.config()?.publish;
        let repo = Repo::parse(&set.repo)?;
        let draft = with_doc(&state, &path, |s| s.publish_work(&ask, &set))?.run(now_ms())?;
        draft.check()?;
        with_doc(&state, &path, |s| s.press_publish(&draft, &repo, now_ms()))?;
        let dir = folder(&config::data_dir()?, &repo);
        draft.publish(&set, &repo, &dir, &today())?;
        if Pick::of(&set) != ask.pick {
            (set.process, set.sources, set.tokens) =
                (ask.pick.process, ask.pick.sources, ask.pick.tokens);
            // 글은 이미 올라갔다. 고른 것을 기억하지 못해도 실패라고 하지 않는다
            if let Err(e) = keep(&state, set) {
                eprintln!("{e}");
            }
        }
        view(&state, &path)
    })
    .await
}

#[tauri::command]
pub(crate) async fn publish_remove(
    id: String,
    path: String,
    app: AppHandle,
) -> Result<PublishView, String> {
    aside(app, move |state| {
        let set = state.config()?.publish;
        let repo = Repo::parse(&set.repo)?;
        take_down(&set, &repo, &folder(&config::data_dir()?, &repo), &id)?;
        view(&state, &path)
    })
    .await
}

/// 방금 올린 판이 웹에서 열리나. 공개된 그 쪽 하나만 받아 본다
#[tauri::command]
pub(crate) async fn publish_live(path: String, app: AppHandle) -> Result<bool, String> {
    aside(app, move |state| {
        let set = state.config()?.publish;
        let start = with_doc(&state, &path, |s| s.publish_start(&set))?;
        let (url, stamp) = publish::published_at(start, &set, &config::data_dir()?)?;
        yeobaek_brain::fetch::page_has(&url, &stamp)
    })
    .await
}

/// `what`: 내 페이지(`site`), GitHub의 Pages 설정(`pages`), 새 저장소 만들기(`new`), 후원 주소(`support`), 또는 올린 글의 번호
#[tauri::command]
pub(crate) async fn publish_open(what: String, app: AppHandle) -> Result<(), String> {
    aside(app, move |state| {
        let set = state.config()?.publish;
        crate::open::browse(&address(&set, &config::data_dir()?, &what)?)
    })
    .await
}
