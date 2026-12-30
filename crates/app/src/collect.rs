//! 차면 보내기의 두뇌 쪽. 글(세션)과 따로 잠근다: 두뇌를 부르고 출처를 확인하는 몇십 초 동안 편집 기록을 막지 않으려고.
//!
//! - 같은 일은 한 번에 하나만 돈다([`Job`]).
//! - 하루 한도는 자동 수집에만 건다. 사용량은 앱 데이터 폴더의 `auto-usage.db`에 쌓는다(글마다가 아니라 하루 전체로 세야 해서).
//! - 연결이 안 되거나(키 없음) 인증이 끊기면 자동 수집을 멈추고, 이유를 화면에 한 번 알린다. 앱을 다시 열면 다시 시도한다.
//! - 앱 밖에서 풀리는 까닭(Claude Code 로그인, 사용량 한도)이면 [`PAUSE`]만큼만 쉬고 저절로 다시 해 본다.
//! - 시험 두뇌(`mock/...`)일 때만 사용자 컴퓨터 안쪽 주소의 출처를 연다.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, RwLock};
use std::time::{Duration, Instant};

use yeobaek_brain::beside::{Beside, BesideRequest};
use yeobaek_brain::config::Config;
use yeobaek_brain::proxy::{Models, Proxy, Routed, UsageSink};
use yeobaek_brain::scholar::Checker;
use yeobaek_brain::suggest::{SuggestRequest, Suggestions};
use yeobaek_brain::{BrainError, Gathered, Judged, ReviewRequest, Usage};
use yeobaek_store::Store;

use crate::session::{Pending, usage_row};
use crate::state::guarded;

/// 앱 밖에서 풀리는 까닭으로 막혔을 때 쉬는 시간
const PAUSE: Duration = Duration::from_secs(15 * 60);

/// 자동 수집을 멈춘 까닭. `until`이 있으면 그때까지만
struct Stopped {
    why: String,
    until: Option<Instant>,
}

/// 사용자가 누르지 않아도 도는 일. 하루 한도와 멈춘 이유는 함께 본다
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Job {
    Collect,
    /// 검토(반박)
    Review,
    /// 쓸거리 추천
    Suggest,
    /// 같이 쓰기
    Beside,
}

pub struct Collector {
    /// 첫 실행·설정에서 모델을 바꾸면 갈아 끼운다([`Collector::reconfigure`])
    config: RwLock<Config>,
    /// 몇 번째 설정인가(키만 바뀌어도 는다)
    version: AtomicU64,
    /// 연결과 그 연결을 만든 설정의 번호. 두뇌를 부르는 동안 잠겨 있다
    proxy: Mutex<Option<(Proxy, u64)>>,
    /// 같이 쓰기의 연결. 수집이 몇십 초 걸려도 글이 기다리지 않게 따로 둔다
    along: Mutex<Option<(Proxy, u64)>>,
    usage: Mutex<Option<Store>>,
    /// 일마다 돌고 있는지([`Job`] 차례). 따로 센다(두뇌 연결은 함께 쓰므로 실제 호출은 하나씩 간다)
    running: [AtomicBool; 4],
    /// 자동 수집을 멈춘 이유
    stopped: Mutex<Option<Stopped>>,
}

impl Collector {
    /// `usage_db`가 없으면(데이터 폴더를 못 찾음) 한도를 셀 수 없으니 자동 수집을 멈춘다
    pub fn new(config: Config, usage_db: Option<&Path>) -> Self {
        let usage = usage_db.and_then(|p| {
            if let Some(dir) = p.parent() {
                std::fs::create_dir_all(dir).ok()?;
            }
            Store::open(p).ok()
        });
        let stopped = usage.is_none().then(|| Stopped {
            why: "사용량 기록을 열지 못해 자동 수집을 멈췄습니다".into(),
            until: None,
        });
        Self {
            config: RwLock::new(config),
            version: AtomicU64::new(0),
            proxy: Mutex::new(None),
            along: Mutex::new(None),
            usage: Mutex::new(usage),
            running: Default::default(),
            stopped: Mutex::new(stopped),
        }
    }

    /// 지금 이 일을 시작하면 안 되는 이유. 없으면 `None`. 다른 일이 돌고 있는 것은 막는 이유가 아니다
    pub fn hold(&self, job: Job, day: &str) -> Option<String> {
        if self.running[job as usize].load(Ordering::SeqCst) {
            return Some("busy".into());
        }
        if let Some(s) = self.stopped.lock().ok()?.as_ref()
            && s.until.is_none_or(|t| Instant::now() < t)
        {
            return Some(format!("stopped: {}", s.why));
        }
        let budget = self.config.read().ok()?.budget;
        if budget.reached(&self.used_on(day)) {
            return Some("over_budget".into());
        }
        None
    }

    /// 일을 맡는다. 같은 일이 이미 돌고 있으면 `false`
    pub fn start(&self, job: Job) -> bool {
        !self.running[job as usize].swap(true, Ordering::SeqCst)
    }

    pub fn finish(&self, job: Job) {
        self.running[job as usize].store(false, Ordering::SeqCst);
    }

    /// 두뇌를 부르고 출처를 확인한다
    pub fn run(
        &self,
        p: &Pending,
        day: &str,
        also: &mut dyn UsageSink,
    ) -> Result<Routed<Gathered>, BrainError> {
        self.call(day, also, |proxy, sink| {
            let models = self.models()?;
            let check = Checker::standard(models.auto.starts_with("mock/"))?;
            proxy.collect(&p.packet, &p.draft, &check, sink)
        })
    }

    /// 검토(반박)
    pub fn review(
        &self,
        req: &ReviewRequest,
        day: &str,
        also: &mut dyn UsageSink,
    ) -> Result<Routed<Judged>, BrainError> {
        self.call(day, also, |proxy, sink| proxy.review(req, sink))
    }

    /// 저절로 하는 쓸거리 추천
    pub fn suggest(
        &self,
        req: &SuggestRequest,
        day: &str,
        also: &mut dyn UsageSink,
    ) -> Result<Routed<Suggestions>, BrainError> {
        self.call(day, also, |proxy, sink| proxy.suggest(req, true, sink))
    }

    /// 같이 쓰기. `on_text`는 쓰는 중인 글을 받는다
    pub fn beside(
        &self,
        req: &BesideRequest,
        day: &str,
        on_text: &mut dyn FnMut(&str),
        also: &mut dyn UsageSink,
    ) -> Result<Routed<Beside>, BrainError> {
        self.call_on(&self.along, day, also, |proxy, sink| {
            proxy.beside(req, on_text, sink)
        })
    }

    /// 자동 수집 두뇌를 부르고 하루 한도에 센다. `also`에도 똑같이 알린다(글마다 든 양). 몇십 초 걸릴 수 있으니 세션 잠금 밖에서 부른다.
    /// 다시 연결해야 하는 오류면 저절로 하는 일을 모두 멈추고, 앱 밖에서 풀릴 오류면 잠시 쉰다
    fn call<T>(
        &self,
        day: &str,
        also: &mut dyn UsageSink,
        f: impl FnOnce(&mut Proxy, &mut dyn UsageSink) -> Result<T, BrainError>,
    ) -> Result<T, BrainError> {
        self.call_on(&self.proxy, day, also, f)
    }

    fn call_on<T>(
        &self,
        slot: &Mutex<Option<(Proxy, u64)>>,
        day: &str,
        also: &mut dyn UsageSink,
        f: impl FnOnce(&mut Proxy, &mut dyn UsageSink) -> Result<T, BrainError>,
    ) -> Result<T, BrainError> {
        let mut guard = self.connected(slot)?;
        let version = guard.as_ref().map(|(_, v)| *v);
        let mut sink = DaySink {
            usage: &self.usage,
            day,
            also,
        };
        let result = guarded(&mut guard, |(proxy, _)| f(proxy, &mut sink));
        // 부르는 사이에 키나 모델을 바꿨으면 앞 설정의 실패로 멈추지 않는다
        if version == Some(self.version.load(Ordering::SeqCst)) {
            match &result {
                Err(e @ BrainError::Unauthorized) => self.stop(e.to_string(), None),
                Err(e @ BrainError::Blocked(_)) => self.stop(
                    format!(
                        "{e}. {}분마다 자동으로 다시 시도합니다",
                        PAUSE.as_secs() / 60
                    ),
                    Some(Instant::now() + PAUSE),
                ),
                _ => {}
            }
        }
        result
    }

    fn models(&self) -> Result<Models, BrainError> {
        self.config
            .read()
            .map(|c| c.models.clone())
            .map_err(|e| BrainError::Unavailable(e.to_string()))
    }

    /// 두뇌 연결(없으면 만든다). 잡고 있는 동안 다른 호출은 기다린다
    fn connected<'a>(
        &self,
        slot: &'a Mutex<Option<(Proxy, u64)>>,
    ) -> Result<std::sync::MutexGuard<'a, Option<(Proxy, u64)>>, BrainError> {
        let mut guard = slot
            .lock()
            .map_err(|e| BrainError::Unavailable(e.to_string()))?;
        let version = self.version.load(Ordering::SeqCst);
        if guard.as_ref().is_none_or(|(_, v)| *v != version) {
            *guard = None;
            let models = self.models()?;
            // 키가 없거나 모르는 회사면 고칠 때까지 다시 시도해도 같다
            let proxy = Proxy::connect(&models).inspect_err(|e| self.stop(e.to_string(), None))?;
            *guard = Some((proxy, version));
        }
        Ok(guard)
    }

    /// 설정(모델)이나 키가 바뀌었다. 연결 문제로 멈췄던 자동 수집을 다시 연다(사용량 기록을 못 열어 멈춘 것은 그대로).
    /// 연결은 다음 부를 때 새로 한다. 부르는 중인 두뇌를 여기서 기다리면 그동안 창이 멈춘다
    pub fn reconfigure(&self, config: Config) {
        if let Ok(mut c) = self.config.write() {
            *c = config;
        }
        self.version.fetch_add(1, Ordering::SeqCst);
        let usage_ok = self.usage.lock().map(|u| u.is_some()).unwrap_or(false);
        if usage_ok && let Ok(mut s) = self.stopped.lock() {
            *s = None;
        }
    }

    /// 오늘 자동 수집에 쓴 양
    pub fn used_on(&self, day: &str) -> Usage {
        let mut total = Usage::default();
        if let Ok(guard) = self.usage.lock()
            && let Some(store) = guard.as_ref()
            && let Ok(rows) = store.usage_on(day)
        {
            for (_, _, r) in rows {
                total.add(&Usage {
                    input: r.input,
                    output: r.output,
                    cache_read: r.cache_read,
                    searches: r.searches,
                    ..Default::default()
                });
            }
        }
        total
    }

    fn stop(&self, why: String, until: Option<Instant>) {
        if let Ok(mut stopped) = self.stopped.lock() {
            *stopped = Some(Stopped { why, until });
        }
    }
}

struct DaySink<'a> {
    usage: &'a Mutex<Option<Store>>,
    day: &'a str,
    also: &'a mut dyn UsageSink,
}

impl UsageSink for DaySink<'_> {
    fn record(&mut self, brain: &str, model: &str, u: &Usage) -> Result<(), String> {
        let _ = self.also.record(brain, model, u);
        let guard = self.usage.lock().map_err(|e| e.to_string())?;
        let store = guard.as_ref().ok_or("사용량 기록이 없습니다")?;
        store
            .add_usage(self.day, brain, model, &usage_row(u))
            .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use yeobaek_brain::proxy::NoUsage;

    use super::*;
    use crate::state::tests::{changes_while_busy, models, request};

    #[test]
    fn new_settings_do_not_wait_and_an_old_failure_does_not_stop_the_new_one() {
        let dir = std::env::temp_dir().join(format!("yeobaek-settings-{}", std::process::id()));
        let config = |model: &str| Config {
            models: models(model),
            ..Default::default()
        };
        let c = Collector::new(config("mock/old"), Some(&dir.join("usage.db")));
        let day = "2026-12-24";
        assert_eq!(
            c.suggest(&request(), day, &mut NoUsage).unwrap().model,
            "old"
        );
        changes_while_busy(
            |busy| {
                let r = c.call(day, &mut NoUsage, |_, _| {
                    busy();
                    Err::<(), _>(BrainError::Unauthorized)
                });
                assert!(r.is_err());
            },
            || c.reconfigure(config("mock/new")),
        );
        assert_eq!(c.hold(Job::Suggest, day), None, "앞 키의 실패다");
        assert_eq!(
            c.suggest(&request(), day, &mut NoUsage).unwrap().model,
            "new"
        );

        let r = c.call(day, &mut NoUsage, |_, _| {
            Err::<(), _>(BrainError::Unauthorized)
        });
        assert!(r.is_err());
        assert!(c.hold(Job::Suggest, day).unwrap().starts_with("stopped"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_blocked_brain_rests_and_tries_again_by_itself() {
        let dir = std::env::temp_dir().join(format!("yeobaek-blocked-{}", std::process::id()));
        let config = || Config {
            models: models("mock/echo"),
            ..Default::default()
        };
        let c = Collector::new(config(), Some(&dir.join("usage.db")));
        let day = "2026-12-25";
        let blocked = || Err::<(), _>(BrainError::Blocked("한도에 닿았습니다".into()));
        assert!(c.call(day, &mut NoUsage, |_, _| blocked()).is_err());
        for job in [Job::Collect, Job::Review, Job::Suggest] {
            assert_eq!(
                c.hold(job, day).as_deref(),
                Some("stopped: 한도에 닿았습니다. 15분마다 자동으로 다시 시도합니다")
            );
        }
        // 쉬는 시간이 지났다
        c.stopped.lock().unwrap().as_mut().unwrap().until = Some(Instant::now());
        assert_eq!(c.hold(Job::Collect, day), None);

        // 설정을 고치면 기다리지 않는다. 부르는 사이에 고쳤으면 앞 설정의 실패로 쉬지 않는다
        assert!(c.call(day, &mut NoUsage, |_, _| blocked()).is_err());
        c.reconfigure(config());
        assert_eq!(c.hold(Job::Collect, day), None);
        let r = c.call(day, &mut NoUsage, |_, _| {
            c.reconfigure(config());
            blocked()
        });
        assert!(r.is_err());
        assert_eq!(c.hold(Job::Collect, day), None);

        // 한 번만 실패한 것은 쉬지 않는다
        let r = c.call(day, &mut NoUsage, |_, _| {
            Err::<(), _>(BrainError::Unavailable("붐빕니다".into()))
        });
        assert!(r.is_err());
        assert_eq!(c.hold(Job::Collect, day), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_panic_fails_one_call_and_the_next_one_works() {
        let dir = std::env::temp_dir().join(format!("yeobaek-panic-{}", std::process::id()));
        let config = Config {
            models: models("mock/echo"),
            ..Default::default()
        };
        let c = Collector::new(config, Some(&dir.join("usage.db")));
        let day = "2026-12-25";
        let r = c.call(day, &mut NoUsage, |_, _| -> Result<(), _> {
            panic!("시험 패닉")
        });
        assert!(matches!(r, Err(BrainError::Unavailable(_))), "{r:?}");
        assert_eq!(c.hold(Job::Collect, day), None, "멈추지 않는다");
        assert_eq!(
            c.suggest(&request(), day, &mut NoUsage).unwrap().model,
            "echo"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
