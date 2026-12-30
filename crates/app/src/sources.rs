//! 자료원 화면: 켜고 끄기, 하루 횟수, 오늘 부른 횟수, 마지막 결과.
//!
//! 설정은 `config.toml`의 `[sources.<id>]`에, 횟수는 앱 데이터 폴더의 `sources.db`에 남는다(글마다가 아니라 앱 전체로 센다).

use std::path::Path;
use std::sync::{Arc, Mutex};

use serde::Serialize;
use yeobaek_brain::config::{Change, Config};
use yeobaek_brain::custom::{self, Custom, Inspection, Kind, MAX_CUSTOM};
use yeobaek_brain::keys::KeyStore;
use yeobaek_brain::manage::{Known, Plan};
use yeobaek_brain::sources::{BUILTIN, Call, Last, Ledger, Registry, SourceConfig, Tally, info};
use yeobaek_store::Store;

use crate::session::now_ms;

#[derive(Debug, Clone, Serialize)]
pub struct SourceView {
    pub id: String,
    pub name: String,
    pub about: String,
    /// 사람이 보는 첫 쪽. 등록한 곳은 등록한 주소(키 자리는 `{key}` 그대로)
    pub home: String,
    /// 직접 등록한 곳인가(지울 수 있다)
    pub custom: bool,
    /// 새 글을 계속 가져올 수 있는 곳인가
    pub watchable: bool,
    /// 들고 있는 새 글 수([`crate::feeds::Feeds::waiting`])
    pub waiting: usize,
    #[serde(flatten)]
    pub config: SourceConfig,
    pub today: Tally,
}

pub fn view(registry: &Registry) -> Result<Vec<SourceView>, String> {
    let row = |id: String, name: String, about: String, home: String, custom: Option<bool>| {
        Ok(SourceView {
            waiting: 0,
            config: registry.config(&id),
            today: registry.today(&id)?,
            id,
            name,
            about,
            home,
            custom: custom.is_some(),
            watchable: custom == Some(true),
        })
    };
    BUILTIN
        .iter()
        .map(|s| {
            let [id, name, about, home] = [s.id, s.name, s.about, s.home].map(String::from);
            row(id, name, about, home, None)
        })
        .chain(registry.customs().into_iter().map(|(id, c)| {
            let what = match c.kind {
                Kind::Feed => "직접 등록한 RSS",
                Kind::Json => "직접 등록한 JSON API",
            };
            let key = if c.needs_key() {
                ". 키는 키체인에 있습니다"
            } else {
                ""
            };
            let watchable = c.watchable();
            row(id, c.name, format!("{what}{key}"), c.url, Some(watchable))
        }))
        .collect()
}

/// 두뇌에게 알릴 목록. 등록한 주소는 호스트만 보낸다(주소에 열쇠가 든 피드가 있다)
pub fn known(registry: &Registry) -> Result<Vec<Known>, String> {
    let host = |url: &str| {
        let rest = url.split_once("://").map_or(url, |(_, r)| r);
        rest.split(['/', '?', '#']).next().unwrap_or("").to_string()
    };
    Ok(view(registry)?
        .into_iter()
        .map(|v| Known {
            host: registry
                .custom(&v.id)
                .and_then(|c| c.host())
                .unwrap_or_else(|| host(&v.home)),
            id: v.id,
            name: v.name,
            custom: v.custom,
            on: v.config.on,
            per_day: v.config.per_day,
            every_hours: v.config.every_hours,
            watchable: v.watchable,
        })
        .collect())
}

/// 말로 바꾸기의 제안. 아무것도 바꾸지 않는다
#[derive(Debug, Clone, Serialize)]
pub struct PlanView {
    #[serde(flatten)]
    pub plan: Plan,
    pub model: String,
}

/// 앱을 켤 때: 설정과 파일 장부를 건다. 설정에 읽지 못한 줄이 있으면(`None`) 꺼 둔 것이 켜지지 않게 모두 끈다.
/// 장부를 열지 못하면 켜져 있는 동안만 메모리에 센다
pub fn start(
    registry: &Registry,
    config: Option<&Config>,
    keys: Arc<dyn KeyStore>,
    db: Option<&Path>,
    day: fn() -> String,
) {
    registry.set_keys(keys);
    if let Some(c) = config {
        registry.set_customs(c.custom.clone());
    }
    registry.configure(config.map(|c| c.sources.clone()).unwrap_or_else(|| {
        let off = SourceConfig {
            on: false,
            ..SourceConfig::default()
        };
        BUILTIN.iter().map(|s| (s.id.to_string(), off)).collect()
    }));
    match db.map(|p| FileLedger::open(p, day)) {
        Some(Ok(l)) => registry.keep_in(Box::new(l)),
        Some(Err(e)) => eprintln!("자료 찾는 곳 장부를 열지 못했습니다: {e}"),
        None => eprintln!("자료 찾는 곳 장부를 둘 폴더를 찾지 못했습니다"),
    }
}

/// 파일에 적고, 적힌 뒤에 바꾼다(적지 못했는데 켜진 것처럼 돌지 않게)
pub fn save(
    config_path: &Path,
    registry: &Registry,
    id: &str,
    c: SourceConfig,
) -> Result<Config, String> {
    if info(id).is_none() && registry.custom(id).is_none() {
        return Err("모르는 자료 찾는 곳입니다".into());
    }
    let mut c = c.checked();
    if !registry.custom(id).is_some_and(|c| c.watchable()) {
        c.every_hours = 0;
    }
    let config = yeobaek_brain::config::update_at(config_path, &[Change::Source(id.into(), c)])?;
    registry.configure(config.sources.clone());
    Ok(config)
}

/// 등록하기 전에 불러와 본다. 저장하는 것은 없다
pub fn inspect(draft: &Custom, key: &str, query: &str) -> Result<Inspection, String> {
    let key = draft
        .needs_key()
        .then(|| custom::check_key(key))
        .transpose()?;
    custom::inspect(draft, key.as_ref(), query)
}

/// 등록한다. 키는 키체인에만 넣는다. 설정에 적지 못하면 넣은 키도 지운다
pub fn add(
    config_path: &Path,
    registry: &Registry,
    keys: &dyn KeyStore,
    draft: &Custom,
    key: &str,
) -> Result<Config, String> {
    let c = draft.checked()?;
    if c.kind == Kind::Json && c.map.title.is_empty() {
        return Err("먼저 불러와 보고, 제목으로 쓸 칸을 골라 주세요".into());
    }
    let have = registry.customs();
    if have.len() >= MAX_CUSTOM {
        return Err(format!(
            "자료 찾는 곳은 {MAX_CUSTOM}개까지 등록할 수 있습니다"
        ));
    }
    if have.values().any(|h| h.url == c.url) {
        return Err("이미 등록한 주소입니다".into());
    }
    // 지운 자료원의 횟수를 물려받지 않게 번호를 다시 쓰지 않는다
    let mut n = now_ms();
    while have.contains_key(&format!("my-{n}")) {
        n += 1;
    }
    let id = format!("my-{n}");
    let account = custom::key_account(&id);
    if c.needs_key() {
        keys.set(&account, &custom::check_key(key)?)
            .map_err(|e| e.to_string())?;
    }
    let keyed = c.needs_key();
    let saved = yeobaek_brain::config::update_at(
        config_path,
        &[
            Change::AddCustom(id.clone(), c),
            Change::Source(id, SourceConfig::default()),
        ],
    );
    match saved {
        Ok(config) => {
            registry.configure(config.sources.clone());
            registry.set_customs(config.custom.clone());
            Ok(config)
        }
        Err(e) => {
            if keyed && let Err(k) = keys.delete(&account) {
                return Err(format!(
                    "{e}. 키체인에 넣은 키({account})도 지우지 못했습니다: {k}"
                ));
            }
            Err(e)
        }
    }
}

/// 지운다. 키를 먼저 지운다(키를 못 지웠는데 목록에서만 사라지지 않게)
pub fn remove(
    config_path: &Path,
    registry: &Registry,
    keys: &dyn KeyStore,
    id: &str,
) -> Result<Config, String> {
    let c = registry
        .custom(id)
        .ok_or("직접 등록한 자료 찾는 곳만 지울 수 있습니다")?;
    if c.needs_key() {
        keys.delete(&custom::key_account(id))
            .map_err(|e| e.to_string())?;
    }
    let config = yeobaek_brain::config::update_at(config_path, &[Change::RemoveCustom(id.into())])?;
    registry.set_customs(config.custom.clone());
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
    use yeobaek_brain::custom::Map;
    use yeobaek_brain::keys::MemoryKeys;

    fn conf(on: bool, per_day: u32, every_hours: u32) -> SourceConfig {
        SourceConfig {
            on,
            per_day,
            every_hours,
        }
    }

    #[test]
    fn switches_and_counts_survive_a_restart() {
        let dir = temp_dir("sources");
        let (cfg, db) = (dir.join("config.toml"), dir.join("data/sources.db"));
        let day = || "2026-12-23".to_string();
        let r = Registry::default();
        r.keep_in(Box::new(FileLedger::open(&db, day).unwrap()));
        save(&cfg, &r, "arxiv", conf(false, 5000, 6)).unwrap();
        assert!(save(&cfg, &r, "없는곳", conf(true, 1, 0)).is_err());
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
        let get = |id: &str| v.iter().find(|s| s.id == id).unwrap();
        let (c, a) = (get("crossref"), get("arxiv"));
        assert_eq!((a.config.on, a.config.per_day), (false, 1000));
        assert_eq!(
            a.config.every_hours, 0,
            "들어 있는 곳은 계속 가져오지 않는다"
        );
        assert_eq!((c.today.searches, c.today.lookups), (1, 1));
        assert_eq!(
            c.today.last.as_ref().unwrap().error.as_deref(),
            Some("시간 초과")
        );

        // 설정을 못 읽었으면 모두 끈 채로 시작한다
        let closed = Registry::default();
        start(&closed, None, Arc::new(MemoryKeys::default()), None, day);
        assert!(view(&closed).unwrap().iter().all(|s| !s.config.on));

        // 다음 날은 횟수만 새로 센다. 마지막 결과는 남는다
        r.keep_in(Box::new(
            FileLedger::open(&db, || "2026-12-24".to_string()).unwrap(),
        ));
        let t = r.today("crossref").unwrap();
        assert_eq!((t.searches, t.lookups), (0, 0));
        assert!(t.last.is_some());
    }

    /// 키는 키체인에만. 다시 켜도 남고, 지우면 키·설정·켜기가 함께 사라진다
    #[test]
    fn registered_sources_keep_their_keys_in_the_keychain() {
        let dir = temp_dir("custom");
        let cfg = dir.join("config.toml");
        let keys = MemoryKeys::default();
        let r = Registry::default();
        let draft = Custom {
            name: "인구".into(),
            kind: Kind::Json,
            url: "https://a.example/s?apiKey={key}&q={q}".into(),
            header: None,
            map: Map {
                title: "t".into(),
                ..Map::default()
            },
        };
        assert!(
            add(&cfg, &r, &keys, &draft, "").is_err(),
            "키가 없으면 안 된다"
        );
        assert!(!cfg.exists());
        add(&cfg, &r, &keys, &draft, " SECRETKEY1 ").unwrap();
        assert!(
            add(&cfg, &r, &keys, &draft, "SECRETKEY1").is_err(),
            "같은 주소"
        );
        let raw = std::fs::read_to_string(&cfg).unwrap();
        assert!(
            raw.contains("{key}") && !raw.contains("SECRETKEY1"),
            "{raw}"
        );
        let id = r.customs().into_keys().next().unwrap();
        let account = custom::key_account(&id);
        assert_eq!(keys.get(&account).unwrap().unwrap().expose(), "SECRETKEY1");
        assert!(
            !serde_json::to_string(&view(&r).unwrap())
                .unwrap()
                .contains("SECRETKEY1")
        );
        save(&cfg, &r, &id, conf(false, 7, 6)).unwrap();

        // 두뇌에게는 호스트만 알린다
        let told = serde_json::to_string(&known(&r).unwrap()).unwrap();
        assert!(
            told.contains("\"a.example\"") && !told.contains("apiKey"),
            "{told}"
        );
        assert!(told.contains("\"www.crossref.org\""), "{told}");

        let again = Registry::default();
        let config = yeobaek_brain::config::parse(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
        start(
            &again,
            Some(&config),
            Arc::new(MemoryKeys::default()),
            None,
            || "d".into(),
        );
        let v = view(&again).unwrap();
        let mine = v.last().unwrap();
        assert!(mine.custom && !mine.config.on && mine.config.per_day == 7);

        assert!(remove(&cfg, &r, &keys, "arxiv").is_err());
        remove(&cfg, &r, &keys, &id).unwrap();
        assert!(keys.get(&account).unwrap().is_none());
        assert!(!std::fs::read_to_string(&cfg).unwrap().contains(&id));
        assert!(view(&r).unwrap().iter().all(|s| !s.custom));

        // 설정에 적지 못하면 키도 남기지 않는다
        std::fs::write(&cfg, "이건 설정이 아니다 [").unwrap();
        assert!(add(&cfg, &r, &keys, &draft, "SECRETKEY1").is_err());
        assert!(!format!("{:?}", r.customs()).contains("my-"));
        assert!(keys.is_empty());
    }
}
