//! 자료원 화면: 켜고 끄기, 하루 횟수, 오늘 부른 횟수, 마지막 결과.
//!
//! 설정은 `config.toml`의 `[sources.<id>]`에, 횟수는 앱 데이터 폴더의 `sources.db`에 남는다(글마다가 아니라 앱 전체로 센다).

use std::path::Path;
use std::sync::Mutex;

use serde::Serialize;
use yeobaek_brain::config::{Change, Config};
use yeobaek_brain::sources::{
    BUILTIN, Call, Info, Last, Ledger, Registry, SourceConfig, Sources, Tally, info,
};
use yeobaek_store::Store;

use crate::session::now_ms;

#[derive(Debug, Clone, Serialize)]
pub struct SourceView {
    #[serde(flatten)]
    pub info: Info,
    #[serde(flatten)]
    pub config: SourceConfig,
    pub today: Tally,
}

pub fn view(registry: &Registry) -> Result<Vec<SourceView>, String> {
    BUILTIN
        .iter()
        .map(|s| {
            Ok(SourceView {
                info: *s,
                config: registry.config(s.id),
                today: registry.today(s.id)?,
            })
        })
        .collect()
}

/// 앱을 켤 때: 설정과 파일 장부를 건다. 설정을 읽지 못했으면(`None`) 꺼 둔 것이 켜지지 않게 모두 끈다.
/// 장부를 열지 못하면 켜져 있는 동안만 메모리에 센다
pub fn start(
    registry: &Registry,
    sources: Option<Sources>,
    db: Option<&Path>,
    day: fn() -> String,
) {
    registry.configure(sources.unwrap_or_else(|| {
        let off = SourceConfig {
            on: false,
            ..SourceConfig::default()
        };
        BUILTIN.iter().map(|s| (s.id.to_string(), off)).collect()
    }));
    match db.map(|p| FileLedger::open(p, day)) {
        Some(Ok(l)) => registry.keep_in(Box::new(l)),
        Some(Err(e)) => eprintln!("자료원 장부를 열지 못했습니다: {e}"),
        None => eprintln!("자료원 장부를 둘 폴더를 찾지 못했습니다"),
    }
}

/// 파일에 적고, 적힌 뒤에 바꾼다(적지 못했는데 켜진 것처럼 돌지 않게)
pub fn save(
    config_path: &Path,
    registry: &Registry,
    id: &str,
    on: bool,
    per_day: u32,
) -> Result<Config, String> {
    let known = info(id).ok_or("모르는 자료원입니다")?;
    let c = SourceConfig { on, per_day }.checked();
    let config =
        yeobaek_brain::config::update_at(config_path, &[Change::Source(known.id.into(), c)])?;
    registry.configure(config.sources.clone());
    Ok(config)
}

/// 파일 장부
pub struct FileLedger {
    store: Mutex<Store>,
    day: fn() -> String,
}

impl FileLedger {
    pub fn open(path: &Path, day: fn() -> String) -> Result<Self, String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        Ok(Self {
            store: Mutex::new(Store::open(path).map_err(|e| e.to_string())?),
            day,
        })
    }
}

impl Ledger for FileLedger {
    fn today(&self, id: &str) -> Result<Tally, String> {
        let s = self.store.lock().map_err(|e| e.to_string())?;
        let (searches, lookups) = s
            .source_calls(id, &(self.day)())
            .map_err(|e| e.to_string())?;
        let last = s
            .source_last(id)
            .map_err(|e| e.to_string())?
            .map(|(at_ms, error)| Last { at_ms, error });
        Ok(Tally {
            searches,
            lookups,
            last,
        })
    }

    fn record(&self, id: &str, call: Call, error: Option<&str>) -> Result<(), String> {
        let s = self.store.lock().map_err(|e| e.to_string())?;
        s.add_source_call(id, &(self.day)(), now_ms(), call == Call::Search, error)
            .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::tests::temp_dir;

    #[test]
    fn switches_and_counts_survive_a_restart() {
        let dir = temp_dir("sources");
        let (cfg, db) = (dir.join("config.toml"), dir.join("data/sources.db"));
        let day = || "2026-12-23".to_string();
        let r = Registry::default();
        r.keep_in(Box::new(FileLedger::open(&db, day).unwrap()));
        save(&cfg, &r, "arxiv", false, 5000).unwrap();
        assert!(save(&cfg, &r, "없는곳", true, 1).is_err());
        assert!(r.allow("arxiv", Call::Search).is_err(), "바로 듣는다");
        r.call("crossref", Call::Search, || Ok(())).unwrap();
        r.call::<()>("crossref", Call::Lookup, || Err("시간 초과".into()))
            .unwrap_err();

        // 다시 켠다
        let r = Registry::default();
        r.configure(
            yeobaek_brain::config::parse(&std::fs::read_to_string(&cfg).unwrap())
                .unwrap()
                .sources,
        );
        r.keep_in(Box::new(FileLedger::open(&db, day).unwrap()));
        let v = view(&r).unwrap();
        let get = |id: &str| v.iter().find(|s| s.info.id == id).unwrap();
        let (c, a) = (get("crossref"), get("arxiv"));
        assert_eq!((a.config.on, a.config.per_day), (false, 1000));
        assert_eq!((c.today.searches, c.today.lookups), (1, 1));
        assert_eq!(
            c.today.last.as_ref().unwrap().error.as_deref(),
            Some("시간 초과")
        );

        // 설정을 못 읽었으면 모두 끈 채로 시작한다
        let closed = Registry::default();
        start(&closed, None, None, day);
        assert!(view(&closed).unwrap().iter().all(|s| !s.config.on));

        // 다음 날은 횟수만 새로 센다. 마지막 결과는 남는다
        r.keep_in(Box::new(
            FileLedger::open(&db, || "2026-12-24".to_string()).unwrap(),
        ));
        let t = r.today("crossref").unwrap();
        assert_eq!((t.searches, t.lookups), (0, 0));
        assert!(t.last.is_some());
    }
}
