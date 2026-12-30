//! 앱이 드는 상태와, 명령들이 함께 쓰는 도우미: 열린 글 빌리기, 따로 돌리기, 시각, 역할별 두뇌([`Lane`]).

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager, State};
use yeobaek_brain::config::{self, Config};
use yeobaek_brain::keys::KeyStore;
use yeobaek_brain::proxy::{Models, NoUsage, Proxy, Role, Routed, UsageSink};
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
    /// 누른 추천과 다시 쓰기. 써줘와 같은 두뇌지만 서로 기다리지 않게 따로 둔다
    pub(crate) suggester: Lane,
    /// 지금 설정(첫 실행·설정 화면에서 바뀐다)
    pub(crate) config: Mutex<Config>,
    /// 켤 때 설정 파일에서 읽지 못한 것. 고친 뒤 다시 켜야 모두 돌아오므로 그때까지 말한다
    pub(crate) config_error: Option<String>,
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
    /// 같이 쓰기를 켰다. 화면이 알려 줄 때까지는 꺼져 있다
    pub(crate) beside: AtomicBool,
}

impl AppState {
    /// 모델이나 키가 바뀌었다: 모든 두뇌 연결을 버린다(다음 부를 때 새로 연결)
    pub(crate) fn reconnect(&self, config: &Config) {
        self.chat.reconfigure(&config.models);
        self.writer.reconfigure(&config.models);
        self.suggester.reconfigure(&config.models);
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

/// 두뇌를 부르다 앱 안에서 패닉이 나면 그 호출만 실패로 바꾼다. 그냥 두면 연결 잠금이 오염되어
/// 앱을 다시 켤 때까지 모든 호출이 실패하고, 하던 일은 끝났다는 표시를 남기지 못한다.
/// 어디까지 바뀌었는지 모르는 연결은 버린다(다음에 새로 만든다)
pub(crate) fn guarded<C, T>(
    connection: &mut Option<C>,
    f: impl FnOnce(&mut C) -> Result<T, BrainError>,
) -> Result<T, BrainError> {
    let c = connection.as_mut().expect("연결했다");
    match catch_unwind(AssertUnwindSafe(|| f(c))) {
        Ok(result) => result,
        Err(_) => {
            *connection = None;
            Err(BrainError::Unavailable(
                "앱 안에서 문제가 생겨 이번 일은 하지 못했습니다".into(),
            ))
        }
    }
}

/// 역할 하나의 두뇌(대화, 써줘, 추천). 역할마다 따로 둔다(수집이나 써줘가 오래 걸려도 대화는 기다리지 않게).
/// 처음 부를 때 연결한다. 사용량은 부르는 쪽이 준 곳에 알린다([`crate::spent`])
pub(crate) struct Lane {
    role: Role,
    /// 모델과 몇 번째 설정인가(키만 바뀌어도 는다)
    models: Mutex<(Models, u64)>,
    /// 연결과 그 연결을 만든 설정의 번호. 두뇌를 부르는 동안 잠겨 있다.
    /// 그동안 또 부르면 기다리지 않고 따로 이어 부른다([`Lane::with`])
    proxy: Mutex<Option<(Proxy, u64)>>,
}

impl Lane {
    pub(crate) fn new(role: Role, models: &Models) -> Self {
        Self {
            role,
            models: Mutex::new((models.clone(), 0)),
            proxy: Mutex::new(None),
        }
    }

    /// 설정이 바뀌었다. 연결은 다음 부를 때 새로 한다. 부르는 중인 두뇌를 여기서 기다리면 그동안 창이 멈춘다
    pub(crate) fn reconfigure(&self, models: &Models) {
        if let Ok(mut m) = self.models.lock() {
            *m = (models.clone(), m.1 + 1);
        }
    }

    pub(crate) fn models(&self) -> Result<Models, BrainError> {
        Ok(self.current()?.0)
    }

    fn current(&self) -> Result<(Models, u64), BrainError> {
        self.models
            .lock()
            .map(|m| m.clone())
            .map_err(|e| BrainError::Unavailable(e.to_string()))
    }

    /// 앞의 부탁이 아직 돌고 있으면(화면에서는 이미 그만둔 것일 수 있다) 그 끝을 기다리지 않는다
    pub(crate) fn with<T>(
        &self,
        f: impl FnOnce(&mut Proxy) -> Result<T, BrainError>,
    ) -> Result<T, BrainError> {
        let (models, version) = self.current()?;
        let mut guard = match self.proxy.try_lock() {
            Ok(g) => g,
            Err(TryLockError::WouldBlock) => {
                let mut own = Some(Proxy::connect_role(&models, self.role)?);
                return guarded(&mut own, f);
            }
            Err(e) => return Err(BrainError::Unavailable(e.to_string())),
        };
        if guard.as_ref().is_none_or(|(_, v)| *v != version) {
            *guard = None;
            *guard = Some((Proxy::connect_role(&models, self.role)?, version));
        }
        guarded(&mut guard, |c| f(&mut c.0))
    }

    pub(crate) fn ask(
        &self,
        req: &AskRequest,
        sink: &mut dyn UsageSink,
    ) -> Result<Routed, BrainError> {
        self.with(|p| p.ask(req, sink))
    }

    /// 글만 읽기(11-2). 대화 두뇌로 본문만 보낸다
    pub(crate) fn read(
        &self,
        req: &yeobaek_brain::reading::ReadRequest,
        sink: &mut dyn UsageSink,
    ) -> Result<Routed<yeobaek_brain::reading::Reading>, BrainError> {
        self.with(|p| p.read(req, sink))
    }

    /// 쓸거리 추천과 다시 쓰기(사용자가 눌렀을 때)
    pub(crate) fn suggest(
        &self,
        req: &yeobaek_brain::suggest::SuggestRequest,
        sink: &mut dyn UsageSink,
    ) -> Result<Routed<yeobaek_brain::suggest::Suggestions>, BrainError> {
        self.with(|p| p.suggest(req, false, sink))
    }

    /// 말로 자료원 관리. 제안만 받는다. 어느 글의 일도 아니라 사용량은 답에만 싣는다
    pub(crate) fn manage(
        &self,
        req: &yeobaek_brain::manage::ManageRequest,
    ) -> Result<Routed<yeobaek_brain::manage::Plan>, BrainError> {
        self.with(|p| p.manage(req, &mut NoUsage))
    }

    /// 찾아 쓰기의 출처는 링크를 열어 구절을 확인한다. 시험 두뇌(`mock/`)일 때만 이 컴퓨터 안쪽 주소를 연다
    pub(crate) fn make(
        &self,
        req: &MakeRequest,
        sink: &mut dyn UsageSink,
    ) -> Result<Routed<Made>, BrainError> {
        let check = Checker::standard(self.models()?.make.starts_with("mock/"))?;
        self.with(|p| p.make(req, &check, sink))
    }

    /// 블록은 찾지 않는다. 근거 확인은 프록시 안([`yeobaek_brain::block::check`])에서 한다
    pub(crate) fn block(
        &self,
        req: &yeobaek_brain::block::BlockRequest,
        sink: &mut dyn UsageSink,
    ) -> Result<Routed<yeobaek_brain::block::Checked>, BrainError> {
        self.with(|p| p.block(req, sink))
    }
}

/// 잠금을 `wait`까지만 기다려 빌린다. 그래도 바쁘면 `None`
pub(crate) fn lock_within<T>(lock: &Mutex<T>, wait: Duration) -> Option<MutexGuard<'_, T>> {
    let end = Instant::now() + wait;
    loop {
        match lock.try_lock() {
            Ok(g) => return Some(g),
            Err(TryLockError::WouldBlock) if Instant::now() < end => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => return None,
        }
    }
}

/// 오래 걸리는 명령(두뇌, 서재, 키체인, 조판)을 화면을 막지 않게 따로 돌린다.
/// `async`가 아닌 명령은 창과 같은 스레드에서 돌아, 도는 동안 창이 멎는다. 색인을 만지는 명령은 모두 이것을 지난다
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

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::mpsc::channel;
    use std::time::{Duration, Instant};

    use yeobaek_brain::suggest::{Material, MaterialKind, SuggestRequest};

    use super::*;

    pub(crate) fn models(model: &str) -> Models {
        Models {
            chat: model.into(),
            auto: model.into(),
            make: model.into(),
            photo: String::new(),
        }
    }

    pub(crate) fn request() -> SuggestRequest {
        SuggestRequest {
            materials: vec![Material {
                kind: MaterialKind::Purpose,
                title: "하고 싶은 말".into(),
                text: "나무 그늘 이야기".into(),
                card: None,
                at: None,
                prev: None,
                end: None,
            }],
            ..Default::default()
        }
    }

    /// 바쁜 색인은 정한 만큼만 기다린다. 그 안에 풀리면 빌린다
    #[test]
    fn a_busy_lock_is_waited_for_only_so_long() {
        let lock = Mutex::new(1);
        let held = lock.lock().unwrap();
        let at = Instant::now();
        assert!(lock_within(&lock, Duration::ZERO).is_none());
        assert!(at.elapsed() < Duration::from_millis(500));
        assert!(lock_within(&lock, Duration::from_millis(30)).is_none());
        std::thread::scope(|t| {
            let got = t.spawn(|| lock_within(&lock, Duration::from_secs(10)).map(|g| *g));
            std::thread::sleep(Duration::from_millis(30));
            drop(held);
            assert_eq!(got.join().unwrap(), Some(1));
        });
    }

    /// `async`가 아닌 명령은 창의 스레드에서 돈다. 거기서 색인이나 키체인을 만지면 창이 멎는다
    #[test]
    fn commands_on_the_window_thread_do_not_touch_the_index() {
        let files = [
            include_str!("commands/asking.rs"),
            include_str!("commands/auto.rs"),
            include_str!("commands/blocks.rs"),
            include_str!("commands/close.rs"),
            include_str!("commands/doc.rs"),
            include_str!("commands/library.rs"),
            include_str!("commands/settings.rs"),
            include_str!("commands/sources.rs"),
        ];
        let slow = [
            "with_index(",
            "try_search(",
            "refresh_library(",
            "add_from_library(",
            "state.index",
            "state.keys",
            "look(",
            "source_views(",
        ];
        let mut seen = 0;
        for f in files {
            let f = f.replace("\r\n", "\n");
            for body in f.split("#[tauri::command]\n").skip(1) {
                let body = body.split("\n}\n").next().unwrap();
                seen += 1;
                if !body.starts_with("pub(crate) async fn") {
                    let bad: Vec<_> = slow.iter().filter(|s| body.contains(**s)).collect();
                    assert!(bad.is_empty(), "{bad:?}: {body}");
                }
            }
        }
        assert!(seen > 40, "{seen}");
    }

    /// 두뇌를 부르는 동안(`hold`가 잠금을 쥔 동안) 설정을 바꿔도(`change`) 기다리지 않는다
    pub(crate) fn changes_while_busy(
        hold: impl FnOnce(&mut dyn FnMut()) + Send,
        change: impl FnOnce(),
    ) {
        let (started, wait) = channel();
        let (go, gate) = channel::<()>();
        std::thread::scope(|t| {
            t.spawn(move || {
                hold(&mut || {
                    started.send(()).unwrap();
                    let _ = gate.recv_timeout(Duration::from_secs(5));
                })
            });
            wait.recv().unwrap();
            let at = Instant::now();
            change();
            assert!(
                at.elapsed() < Duration::from_secs(2),
                "부르는 중인 두뇌를 기다렸다"
            );
            go.send(()).unwrap();
        });
    }

    #[test]
    fn new_settings_do_not_wait_for_a_running_call_and_apply_to_the_next() {
        let lane = Lane::new(Role::Make, &models("mock/old"));
        assert_eq!(lane.suggest(&request(), &mut NoUsage).unwrap().model, "old");
        changes_while_busy(
            |busy| {
                lane.with(|_| {
                    busy();
                    Ok(())
                })
                .unwrap()
            },
            || lane.reconfigure(&models("mock/new")),
        );
        assert_eq!(lane.suggest(&request(), &mut NoUsage).unwrap().model, "new");
    }

    /// 그만둔 부탁이 아직 돌고 있어도 다음 부탁은 바로 간다
    #[test]
    fn a_new_call_does_not_wait_for_a_running_one() {
        let lane = Lane::new(Role::Make, &models("mock/echo"));
        changes_while_busy(
            |busy| {
                lane.with(|_| {
                    busy();
                    Ok(())
                })
                .unwrap()
            },
            || {
                assert_eq!(
                    lane.suggest(&request(), &mut NoUsage).unwrap().model,
                    "echo"
                )
            },
        );
        assert_eq!(
            lane.suggest(&request(), &mut NoUsage).unwrap().model,
            "echo"
        );
    }
}
