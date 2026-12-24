//! 앱이 드는 상태와, 명령들이 함께 쓰는 도우미: 열린 글 빌리기, 따로 돌리기, 시각, 역할별 두뇌([`Lane`]).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, Mutex};

use tauri::{AppHandle, Manager, State};
use yeobaek_brain::config::{self, Config};
use yeobaek_brain::keys::KeyStore;
use yeobaek_brain::proxy::{Models, NoUsage, Proxy, Role, Routed};
use yeobaek_brain::scholar::Checker;
use yeobaek_brain::{AskRequest, BrainError, Made, MakeRequest};
use yeobaek_library::{Index, Library};

use crate::collect::Collector;
use crate::feeds;
use crate::session::{Clock, Session, now_ms};

pub(crate) struct AppState {
    pub(crate) session: Mutex<Option<Session>>,
    /// 실행할 때 준 글 경로(`yeobaek-app 본문.txt`). 화면이 처음 뜰 때 연다
    pub(crate) initial: Option<PathBuf>,
    pub(crate) collector: Collector,
    pub(crate) feeds: feeds::Feeds,
    pub(crate) chat: Lane,
    pub(crate) writer: Lane,
    /// 지금 설정(첫 실행·설정 화면에서 바뀐다)
    pub(crate) config: Mutex<Config>,
    pub(crate) keys: Arc<dyn KeyStore>,
    /// 고른 서재. 첫 실행 전에는 없다
    pub(crate) library: Mutex<Option<Library>>,
    /// 서재 색인(앱 데이터 폴더). 처음 쓸 때 연다
    pub(crate) index: Mutex<Option<Index>>,
    /// 뒤에서 서재를 훑는 중(겹쳐 돌지 않게)
    pub(crate) reindexing: AtomicBool,
    /// 닫기: 화면이 저장을 마쳤으니 정말 닫아도 된다
    pub(crate) may_exit: AtomicBool,
    /// 닫기를 화면에 물은 중이다(몇 번째 물음인가, 0이면 묻지 않는 중)
    pub(crate) closing: AtomicU64,
    /// 화면이 닫기 물음을 받았다(살아 있다). 받지 않으면 앱이 대신 저장한다
    pub(crate) close_acked: AtomicBool,
    /// 검토 보기를 켰다(앱 전체. 다른 글을 열어도 그대로)
    pub(crate) reviewing: AtomicBool,
    /// 멈추면 저절로 쓸거리를 추천한다. 화면이 알려 줄 때까지는 꺼져 있다
    pub(crate) suggesting: AtomicBool,
}

impl AppState {
    /// 모델이나 키가 바뀌었다: 모든 두뇌 연결을 버린다(다음 부를 때 새로 연결)
    pub(crate) fn reconnect(&self, config: &Config) {
        self.chat.reconfigure(&config.models);
        self.writer.reconfigure(&config.models);
        self.collector.reconfigure(config.clone());
    }

    pub(crate) fn config(&self) -> Result<Config, String> {
        self.config
            .lock()
            .map(|c| c.clone())
            .map_err(|e| e.to_string())
    }

    pub(crate) fn set_config(&self, config: Config) {
        self.reconnect(&config);
        if let Ok(mut c) = self.config.lock() {
            *c = config;
        }
    }
}

/// 역할 하나의 두뇌(대화, 써줘). 역할마다 따로 둔다(수집이나 써줘가 오래 걸려도 대화는 기다리지 않게).
/// 처음 부를 때 연결한다. 사용량은 답과 함께 글별 기록에 남기므로(`finish_ask`, `finish_make`) 여기서는 버린다
pub(crate) struct Lane {
    role: Role,
    models: Mutex<Models>,
    proxy: Mutex<Option<Proxy>>,
}

impl Lane {
    pub(crate) fn new(role: Role, models: &Models) -> Self {
        Self {
            role,
            models: Mutex::new(models.clone()),
            proxy: Mutex::new(None),
        }
    }

    pub(crate) fn reconfigure(&self, models: &Models) {
        if let Ok(mut m) = self.models.lock() {
            *m = models.clone();
        }
        if let Ok(mut p) = self.proxy.lock() {
            *p = None;
        }
    }

    pub(crate) fn models(&self) -> Result<Models, BrainError> {
        self.models
            .lock()
            .map(|m| m.clone())
            .map_err(|e| BrainError::Unavailable(e.to_string()))
    }

    pub(crate) fn with<T>(
        &self,
        f: impl FnOnce(&mut Proxy) -> Result<T, BrainError>,
    ) -> Result<T, BrainError> {
        let mut guard = self
            .proxy
            .lock()
            .map_err(|e| BrainError::Unavailable(e.to_string()))?;
        if guard.is_none() {
            *guard = Some(Proxy::connect_role(&self.models()?, self.role)?);
        }
        f(guard.as_mut().expect("방금 넣었다"))
    }

    pub(crate) fn ask(&self, req: &AskRequest) -> Result<Routed, BrainError> {
        self.with(|p| p.ask(req, &mut NoUsage))
    }

    /// 글만 읽기(11-2). 대화 두뇌로 본문만 보낸다
    pub(crate) fn read(
        &self,
        req: &yeobaek_brain::reading::ReadRequest,
    ) -> Result<Routed<yeobaek_brain::reading::Reading>, BrainError> {
        self.with(|p| p.read(req, &mut NoUsage))
    }

    /// 쓸거리 추천(사용자가 눌렀을 때)
    pub(crate) fn suggest(
        &self,
        req: &yeobaek_brain::suggest::SuggestRequest,
    ) -> Result<Routed<yeobaek_brain::suggest::Suggestions>, BrainError> {
        self.with(|p| p.suggest(req, false, &mut NoUsage))
    }

    /// 말로 자료원 관리. 제안만 받는다
    pub(crate) fn manage(
        &self,
        req: &yeobaek_brain::manage::ManageRequest,
    ) -> Result<Routed<yeobaek_brain::manage::Plan>, BrainError> {
        self.with(|p| p.manage(req, &mut NoUsage))
    }

    /// 찾아 쓰기의 출처는 링크를 열어 구절을 확인한다. 시험 두뇌(`mock/`)일 때만 이 컴퓨터 안쪽 주소를 연다
    pub(crate) fn make(&self, req: &MakeRequest) -> Result<Routed<Made>, BrainError> {
        let check = Checker::standard(self.models()?.make.starts_with("mock/"))?;
        self.with(|p| p.make(req, &check, &mut NoUsage))
    }

    /// 블록은 찾지 않는다. 근거 확인은 프록시 안([`yeobaek_brain::block::check`])에서 한다
    pub(crate) fn block(
        &self,
        req: &yeobaek_brain::block::BlockRequest,
    ) -> Result<Routed<yeobaek_brain::block::Checked>, BrainError> {
        self.with(|p| p.block(req, &mut NoUsage))
    }
}

/// 오래 걸리는 명령(두뇌, 서재, 조판)을 화면을 막지 않게 따로 돌린다
pub(crate) async fn aside<T: Send + 'static>(
    app: AppHandle,
    f: impl FnOnce(State<'_, AppState>) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(move || f(app.state()))
        .await
        .map_err(|e| e.to_string())?
}

pub(crate) fn config_path() -> Result<PathBuf, String> {
    config::path().ok_or_else(|| "설정 폴더를 찾지 못했습니다".to_string())
}

/// 지금 시각과, 사용자 시간대로 오늘 0시. 한국에서 UTC를 쓰면 오전 9시에 "오늘"이 바뀐다
pub(crate) fn clock() -> Clock {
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

/// 사용자 시간대의 오늘(하루 한도를 세는 날)
pub(crate) fn today() -> String {
    jiff::Zoned::now().date().to_string()
}

/// 화면이 본 글이 아직 열려 있을 때만. 글을 바꾸는 사이에 온 늦은 부탁이 다른 글에 쓰지 않게 한다
pub(crate) fn with_doc<T>(
    state: &AppState,
    path: &str,
    f: impl FnOnce(&mut Session) -> Result<T, String>,
) -> Result<T, String> {
    with_session(state, |s| {
        if s.path().display().to_string() != path {
            return Err("그사이 다른 글을 열었습니다".into());
        }
        f(s)
    })
}

/// 부탁을 만들 때의 글이 아직 열려 있을 때만. 두뇌를 기다리는 사이에 글을 바꿨으면 받은 것(`what`)을 버린다
pub(crate) fn with_same<T>(
    state: &AppState,
    path: &Path,
    what: &str,
    f: impl FnOnce(&mut Session) -> Result<T, String>,
) -> Result<T, String> {
    with_session(state, |s| {
        if s.path() != path {
            return Err(format!("그사이 다른 글을 열어 {what} 버렸습니다"));
        }
        f(s)
    })
}

pub(crate) fn with_session<T>(
    state: &AppState,
    f: impl FnOnce(&mut Session) -> Result<T, String>,
) -> Result<T, String> {
    let mut guard = state.session.lock().map_err(|e| e.to_string())?;
    let session = guard.as_mut().ok_or("열린 글이 없습니다")?;
    f(session)
}
