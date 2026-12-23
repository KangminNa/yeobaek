//! 차면 보내기의 두뇌 쪽. 글(세션)과 따로 잠근다: 두뇌를 부르고 출처를 확인하는 몇십 초 동안 편집 기록을 막지 않으려고.
//!
//! - 한 번에 하나만 돈다(`busy`).
//! - 하루 한도는 자동 수집에만 건다. 사용량은 앱 데이터 폴더의 `auto-usage.db`에 쌓는다(글마다가 아니라 하루 전체로 세야 해서).
//! - 연결이 안 되거나(키 없음) 인증이 끊기면 자동 수집을 멈추고, 이유를 화면에 한 번 알린다. 앱을 다시 열면 다시 시도한다.
//! - 시험 두뇌(`mock/...`)일 때만 사용자 컴퓨터 안쪽 주소의 출처를 연다.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, RwLock};

use yeobaek_brain::config::Config;
use yeobaek_brain::proxy::{Proxy, Routed, UsageSink};
use yeobaek_brain::scholar::Checker;
use yeobaek_brain::suggest::{SuggestRequest, Suggestions};
use yeobaek_brain::{BrainError, Gathered, Judged, ReviewRequest, Usage};
use yeobaek_store::{Store, UsageRow};

use crate::session::Pending;

pub struct Collector {
    /// 첫 실행·설정에서 모델을 바꾸면 갈아 끼운다([`Collector::reconfigure`])
    config: RwLock<Config>,
    proxy: Mutex<Option<Proxy>>,
    usage: Mutex<Option<Store>>,
    busy: AtomicBool,
    /// 검토(반박)가 돌고 있다. 수집과 따로 센다(두뇌 연결은 함께 쓰므로 실제 호출은 하나씩 간다)
    reviewing: AtomicBool,
    /// 저절로 하는 쓸거리 추천이 돌고 있다
    suggesting: AtomicBool,
    /// 자동 수집을 멈춘 이유
    stopped: Mutex<Option<String>>,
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
        let stopped = usage
            .is_none()
            .then(|| "사용량 기록을 열지 못해 자동 수집을 멈췄습니다".to_string());
        Self {
            config: RwLock::new(config),
            proxy: Mutex::new(None),
            usage: Mutex::new(usage),
            busy: AtomicBool::new(false),
            reviewing: AtomicBool::new(false),
            suggesting: AtomicBool::new(false),
            stopped: Mutex::new(stopped),
        }
    }

    /// 지금 보내면 안 되는 이유. 없으면 `None`
    pub fn hold(&self, day: &str) -> Option<String> {
        if self.busy.load(Ordering::SeqCst) {
            return Some("busy".into());
        }
        if let Some(why) = self.stopped.lock().ok()?.clone() {
            return Some(format!("stopped: {why}"));
        }
        let budget = self.config.read().ok()?.budget;
        if budget.reached(&self.used_on(day)) {
            return Some("over_budget".into());
        }
        None
    }

    /// 지금 검토를 보내면 안 되는 이유. 하루 한도와 멈춘 이유는 자동 수집과 같이 본다
    pub fn review_hold(&self, day: &str) -> Option<String> {
        if self.reviewing.load(Ordering::SeqCst) {
            return Some("busy".into());
        }
        match self.hold(day) {
            Some(h) if h == "busy" => None,
            other => other,
        }
    }

    /// 검토를 맡는다. 이미 하나가 돌고 있으면 `false`
    pub fn start_review(&self) -> bool {
        !self.reviewing.swap(true, Ordering::SeqCst)
    }

    pub fn finish_review(&self) {
        self.reviewing.store(false, Ordering::SeqCst);
    }

    /// 검토(반박)를 부른다. 자동 수집 두뇌와 하루 한도를 쓴다. 세션 잠금 밖에서 부른다
    pub fn review(&self, req: &ReviewRequest, day: &str) -> Result<Routed<Judged>, BrainError> {
        let result = (|| {
            let mut guard = self.connected()?;
            let proxy = guard.as_mut().expect("연결했다");
            let mut sink = DaySink {
                usage: &self.usage,
                day,
            };
            proxy.review(req, &mut sink)
        })();
        if let Err(e @ BrainError::Unauthorized) = &result {
            self.stop(e.to_string());
        }
        result
    }

    /// 지금 저절로 추천하면 안 되는 이유. 하루 한도와 멈춘 이유는 자동 수집과 같이 본다
    pub fn suggest_hold(&self, day: &str) -> Option<String> {
        if self.suggesting.load(Ordering::SeqCst) {
            return Some("busy".into());
        }
        self.hold(day).filter(|h| h != "busy")
    }

    pub fn start_suggest(&self) -> bool {
        !self.suggesting.swap(true, Ordering::SeqCst)
    }

    pub fn finish_suggest(&self) {
        self.suggesting.store(false, Ordering::SeqCst);
    }

    /// 저절로 하는 쓸거리 추천. 자동 수집 두뇌와 하루 한도를 쓴다. 세션 잠금 밖에서 부른다
    pub fn suggest(
        &self,
        req: &SuggestRequest,
        day: &str,
    ) -> Result<Routed<Suggestions>, BrainError> {
        let result = (|| {
            let mut guard = self.connected()?;
            let proxy = guard.as_mut().expect("연결했다");
            let mut sink = DaySink {
                usage: &self.usage,
                day,
            };
            proxy.suggest(req, true, &mut sink)
        })();
        if let Err(e @ BrainError::Unauthorized) = &result {
            self.stop(e.to_string());
        }
        result
    }

    /// 두뇌 연결(없으면 만든다). 잡고 있는 동안 다른 호출은 기다린다
    fn connected(&self) -> Result<std::sync::MutexGuard<'_, Option<Proxy>>, BrainError> {
        let mut guard = self
            .proxy
            .lock()
            .map_err(|e| BrainError::Unavailable(e.to_string()))?;
        if guard.is_none() {
            let models = self
                .config
                .read()
                .map_err(|e| BrainError::Unavailable(e.to_string()))?
                .models
                .clone();
            // 키가 없거나 모르는 회사면 고칠 때까지 다시 시도해도 같다
            let proxy = Proxy::connect(&models).inspect_err(|e| self.stop(e.to_string()))?;
            *guard = Some(proxy);
        }
        Ok(guard)
    }

    /// 설정(모델)이나 키가 바뀌었다. 연결을 버리고, 연결 문제로 멈췄던 자동 수집을 다시 연다
    /// (사용량 기록을 못 열어 멈춘 것은 그대로)
    pub fn reconfigure(&self, config: Config) {
        if let Ok(mut c) = self.config.write() {
            *c = config;
        }
        if let Ok(mut p) = self.proxy.lock() {
            *p = None;
        }
        let usage_ok = self.usage.lock().map(|u| u.is_some()).unwrap_or(false);
        if usage_ok && let Ok(mut s) = self.stopped.lock() {
            *s = None;
        }
    }

    /// 수집을 맡는다. 이미 하나가 돌고 있으면 `false`
    pub fn start(&self) -> bool {
        !self.busy.swap(true, Ordering::SeqCst)
    }

    pub fn finish(&self) {
        self.busy.store(false, Ordering::SeqCst);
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
                });
            }
        }
        total
    }

    /// 두뇌를 부르고 출처를 확인한다. 몇십 초 걸릴 수 있으니 세션 잠금 밖에서 부른다.
    /// 다시 연결해야 하는 오류면 자동 수집을 멈춘다
    pub fn run(&self, p: &Pending, day: &str) -> Result<Routed<Gathered>, BrainError> {
        let result = self.call(p, day);
        if let Err(e @ BrainError::Unauthorized) = &result {
            self.stop(e.to_string());
        }
        result
    }

    fn stop(&self, why: String) {
        if let Ok(mut stopped) = self.stopped.lock() {
            *stopped = Some(why);
        }
    }

    fn call(&self, p: &Pending, day: &str) -> Result<Routed<Gathered>, BrainError> {
        let models = self
            .config
            .read()
            .map_err(|e| BrainError::Unavailable(e.to_string()))?
            .models
            .clone();
        let mut guard = self.connected()?;
        let proxy = guard.as_mut().expect("연결했다");
        let check = Checker::standard(models.auto.starts_with("mock/"))?;
        let mut sink = DaySink {
            usage: &self.usage,
            day,
        };
        proxy.collect(&p.packet, &p.draft, &check, &mut sink)
    }
}

struct DaySink<'a> {
    usage: &'a Mutex<Option<Store>>,
    day: &'a str,
}

impl UsageSink for DaySink<'_> {
    fn record(&mut self, brain: &str, model: &str, u: &Usage) -> Result<(), String> {
        let guard = self.usage.lock().map_err(|e| e.to_string())?;
        let store = guard.as_ref().ok_or("사용량 기록이 없습니다")?;
        let row = UsageRow {
            input: u.input,
            output: u.output,
            cache_read: u.cache_read,
            searches: u.searches,
        };
        store
            .add_usage(self.day, brain, model, &row)
            .map_err(|e| e.to_string())
    }
}
