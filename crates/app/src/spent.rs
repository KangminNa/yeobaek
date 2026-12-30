//! 이 글에 쓴 토큰. 두뇌를 부를 때마다 쓰임과 함께 그 글의 기록에 남긴다(이벤트 `spent`).
//!
//! - 저절로 부른 것, 실패한 것, 화면에서 그만둔 것도 든 만큼 남긴다.
//! - 기다리는 사이 다른 글을 열었으면 답은 버리지만, 든 양은 부탁한 글의 기록에 남긴다.
//! - 사람과 AI가 쓴 몫을 견주는 숫자가 아니다. 기록은 이 컴퓨터에만 있다.
//! - 하루 한도는 따로 센다([`crate::collect`]).

use std::path::Path;
use std::sync::Mutex;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use yeobaek_brain::proxy::UsageSink;
use yeobaek_brain::{BrainError, Usage};
use yeobaek_store::{Spent, Store};

use crate::session::{Session, db_path, err, now_ms, usage_row};
use crate::state::AppState;

/// 무엇에 썼나
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Work {
    Collect,
    Review,
    Suggest,
    Beside,
    Chat,
    Make,
    Block,
    Read,
}

impl Work {
    fn name(self) -> &'static str {
        match self {
            Work::Collect => "collect",
            Work::Review => "review",
            Work::Suggest => "suggest",
            Work::Beside => "beside",
            Work::Chat => "chat",
            Work::Make => "make",
            Work::Block => "block",
            Work::Read => "read",
        }
    }
}

/// 부르는 동안 든 양을 모아 둔다. 두뇌 연결이 잠겨 있는 동안 글의 기록을 잠그지 않으려고 나중에 적는다
#[derive(Default)]
pub struct Tally(Vec<(String, String, Usage)>);

impl UsageSink for Tally {
    fn record(&mut self, brain: &str, model: &str, usage: &Usage) -> Result<(), String> {
        self.0.push((brain.into(), model.into(), *usage));
        Ok(())
    }
}

impl Tally {
    #[cfg(test)]
    pub(crate) fn searches(&self) -> u64 {
        self.0.iter().map(|(_, _, u)| u.searches).sum()
    }

    fn rows(self, work: Work, auto: bool, failed: bool) -> Vec<Spent> {
        self.0
            .into_iter()
            .map(|(brain, model, u)| Spent {
                job: work.name().into(),
                auto,
                failed,
                brain,
                model,
                usage: usage_row(&u),
                helper: u.helper,
            })
            .collect()
    }
}

/// 두뇌를 부르고 든 양을 `path` 글에 남긴다. 남기지 못해도 받은 답은 그대로 돌려준다. 세션 잠금 밖에서 부른다
pub(crate) fn tally<T>(
    app: &AppHandle,
    path: &Path,
    work: Work,
    auto: bool,
    call: impl FnOnce(&mut dyn UsageSink) -> Result<T, BrainError>,
) -> Result<T, BrainError> {
    let (result, kept) = tally_in(&app.state::<AppState>().session, path, work, auto, call);
    if kept {
        let _ = app.emit("spent", path);
    }
    result
}

/// 받은 답과, 기록에 더한 것이 있는지
fn tally_in<T>(
    session: &Mutex<Option<Session>>,
    path: &Path,
    work: Work,
    auto: bool,
    call: impl FnOnce(&mut dyn UsageSink) -> Result<T, BrainError>,
) -> (Result<T, BrainError>, bool) {
    let mut t = Tally::default();
    let result = call(&mut t);
    let rows = t.rows(work, auto, result.is_err());
    let kept = !rows.is_empty()
        && keep(session, path, &rows)
            .inspect_err(|e| eprintln!("사용량을 기록하지 못했습니다: {e}"))
            .is_ok();
    (result, kept)
}

fn keep(session: &Mutex<Option<Session>>, path: &Path, rows: &[Spent]) -> Result<(), String> {
    let guard = session.lock().map_err(|e| e.to_string())?;
    match guard.as_ref().filter(|s| s.path() == path) {
        Some(s) => add(&s.store, rows),
        None => {
            drop(guard);
            add_closed(path, rows)
        }
    }
}

/// 열려 있지 않은 글의 기록에 남긴다. 그사이 글을 지우거나 옮겼으면 기록을 새로 만들지 않는다
fn add_closed(path: &Path, rows: &[Spent]) -> Result<(), String> {
    let db = db_path(path)?;
    if !db.exists() {
        return Err("그 글의 기록이 없습니다".into());
    }
    add(&Store::open(&db).map_err(err)?, rows)
}

fn add(store: &Store, rows: &[Spent]) -> Result<(), String> {
    rows.iter()
        .try_for_each(|r| store.add_spent(now_ms(), r))
        .map_err(err)
}

/// 정보 칸 "이 글에 쓴 토큰"
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SpentView {
    /// 입력 + 출력(다른 모델에게 시킨 것까지)
    pub total: u64,
    /// 다시 읽은 것(캐시). `total`에 넣지 않는다
    pub cached: u64,
    /// 쓰임마다, 많이 든 것부터
    pub rows: Vec<SpentLine>,
    /// 쓰임을 남기기 전 판이 적은 양. `total`에 들어 있다
    pub before: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SpentLine {
    pub job: String,
    pub auto: bool,
    pub calls: u64,
    pub failed: u64,
    pub tokens: u64,
}

impl Session {
    pub fn spent_view(&self) -> Result<SpentView, String> {
        let old = self.store.usage_total().map_err(err)?;
        let before = old.input + old.output;
        let mut v = SpentView {
            total: before,
            cached: old.cache_read,
            rows: vec![],
            before,
        };
        for r in self.store.spent().map_err(err)? {
            let tokens = r.usage.input + r.usage.output + r.helper;
            v.total += tokens;
            v.cached += r.usage.cache_read;
            v.rows.push(SpentLine {
                job: r.job,
                auto: r.auto,
                calls: r.calls,
                failed: r.failed,
                tokens,
            });
        }
        v.rows.sort_by_key(|r| std::cmp::Reverse(r.tokens));
        Ok(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yeobaek_brain::proxy::Role;

    use crate::session::tests::session;
    use crate::state::Lane;
    use crate::state::tests::{models, request};

    fn one(input: u64, helper: u64) -> Usage {
        Usage {
            input,
            output: 5,
            cache_read: 1_000,
            searches: 1,
            helper,
        }
    }

    fn rows(work: Work, auto: bool, failed: bool, u: Usage) -> Vec<Spent> {
        let mut t = Tally::default();
        t.record("mock", "echo", &u).unwrap();
        t.rows(work, auto, failed)
    }

    #[test]
    fn the_view_adds_everything_that_was_spent_on_this_text() {
        let s = session("글");
        let empty = s.spent_view().unwrap();
        assert_eq!((empty.total, empty.rows.len()), (0, 0));

        add(&s.store, &rows(Work::Chat, false, false, one(10, 0))).unwrap();
        add(&s.store, &rows(Work::Collect, true, false, one(20, 300))).unwrap();
        add(&s.store, &rows(Work::Collect, true, true, one(30, 0))).unwrap();
        // 예전 판이 usage 표에 적은 것
        s.store
            .add_usage("2026-12-20", "mock", "echo", &usage_row(&one(95, 0)))
            .unwrap();

        let v = s.spent_view().unwrap();
        let line = |job: &str, auto, calls, failed, tokens| SpentLine {
            job: job.into(),
            auto,
            calls,
            failed,
            tokens,
        };
        assert_eq!(
            v.rows,
            [
                line("collect", true, 2, 1, 360),
                line("chat", false, 1, 0, 15)
            ]
        );
        assert_eq!((v.before, v.total, v.cached), (100, 475, 4_000));
    }

    /// 두뇌를 부르는 길에서: 받은 답도 실패도 그 글에 남고, 부르지도 못한 것은 남기지 않는다
    #[test]
    fn calls_are_kept_with_the_text_that_asked() {
        let s = session("글");
        let path = s.path().to_path_buf();
        let open = Mutex::new(Some(s));
        let lane = Lane::new(Role::Make, &models("mock/echo"));
        let (r, kept) = tally_in(&open, &path, Work::Suggest, false, |t| {
            lane.suggest(&request(), t)
        });
        assert!(r.is_ok() && kept);
        let (r, kept) = tally_in(&open, &path, Work::Chat, false, |t| {
            t.record("mock", "echo", &one(10, 0)).unwrap();
            Err::<(), _>(BrainError::Refused)
        });
        assert!(r.is_err() && kept);
        let (_, kept) = tally_in(&open, &path, Work::Chat, false, |_| {
            Err::<(), _>(BrainError::Unauthorized)
        });
        assert!(!kept);
        let v = open.lock().unwrap().as_ref().unwrap().spent_view().unwrap();
        let brief: Vec<_> = v
            .rows
            .iter()
            .map(|r| (r.job.as_str(), r.calls, r.failed))
            .collect();
        assert_eq!(brief, [("suggest", 1, 0), ("chat", 1, 1)]);
    }

    /// 기다리는 사이 다른 글을 열었어도 든 양은 부탁한 글에 남는다. 없어진 글의 기록은 만들지 않는다
    #[test]
    fn a_closed_text_still_gets_what_it_spent() {
        let dir = std::env::temp_dir().join(format!("yeobaek-spent-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("본문.txt");
        std::fs::write(&path, "글").unwrap();
        drop(Session::open(&path).unwrap());
        let spent = rows(Work::Make, false, false, one(10, 0));
        keep(&Mutex::new(Some(session("다른 글"))), &path, &spent).unwrap();
        assert_eq!(
            Session::open(&path).unwrap().0.spent_view().unwrap().total,
            15
        );

        let gone = dir.join("없는 글.txt");
        assert!(add_closed(&gone, &spent).is_err());
        assert!(!db_path(&gone).unwrap().exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
