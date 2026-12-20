//! 첫 실행과 설정: 모델 회사 키(키체인), 역할별 모델, 서재 폴더, Claude Code 지난 대화 가져오기, 첫 글.
//!
//! 키는 화면에서 한 번 건너와 곧바로 키체인에 들어간다. 돌려주는 값과 오류 문구에는 키가 없다(어디서 오는지만 알린다).
//! 설정 파일에는 모델 이름, 서재 경로, 가져오기 켬/끔만 쓴다.

use std::path::{Path, PathBuf};

use serde::Serialize;
use yeobaek_brain::BrainError;
use yeobaek_brain::config::{Change, Config};
use yeobaek_brain::keys::{self, KeySource, KeyStore, Secret};
use yeobaek_brain::proxy::Models;
use yeobaek_library::root::Probe;
use yeobaek_library::{Imported, Index, Library, claude_code};

/// 고를 수 있는 모델(지금은 Anthropic만. 다른 회사는 2묶음)
pub const CHOICES: [(&str, &str); 3] = [
    ("anthropic/claude-opus-5-5", "Claude Opus 5.5 · 가장 깊게"),
    (
        "anthropic/claude-sonnet-5-5",
        "Claude Sonnet 5.5 · 빠르고 고르게",
    ),
    (
        "anthropic/claude-haiku-5-5",
        "Claude Haiku 5.5 · 가장 빠르고 싸게",
    ),
];

#[derive(Debug, Clone, Serialize)]
pub struct Choice {
    pub id: String,
    pub label: String,
}

/// 첫 실행 화면이 그릴 것
#[derive(Debug, Clone, Serialize)]
pub struct SetupView {
    /// 서재를 아직 고르지 않았다
    pub first_run: bool,
    /// Anthropic 키가 어디서 오나(키 자체는 보내지 않는다)
    pub key: KeySource,
    /// 키체인을 열지 못한 까닭(있으면)
    pub keychain_error: Option<String>,
    pub models: Models,
    pub choices: Vec<Choice>,
    pub library: Option<String>,
    /// 서재 기본값(`~/여백`)
    pub default_library: Option<String>,
    pub sessions: SessionsView,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct SessionsView {
    /// 이 컴퓨터에서 찾은 Claude Code 대화 수
    pub found: usize,
    /// 그 대화들의 프로젝트 수
    pub projects: usize,
    /// 가져오기를 켰다
    pub enabled: bool,
    /// 이미 가져온 말 수
    pub imported_turns: usize,
}

pub fn view(config: &Config, store: &dyn KeyStore, index: Option<&Index>) -> SetupView {
    let keychain_error = store.get("anthropic").err().map(|e| e.to_string());
    let mut choices: Vec<Choice> = CHOICES
        .iter()
        .map(|(id, label)| Choice {
            id: id.to_string(),
            label: label.to_string(),
        })
        .collect();
    // 설정 파일에 손으로 적은 모델도 고를 수 있게 남긴다
    for m in [
        &config.models.chat,
        &config.models.auto,
        &config.models.make,
    ] {
        if !choices.iter().any(|c| &c.id == m) {
            choices.push(Choice {
                id: m.clone(),
                label: format!("{m} · 설정 파일"),
            });
        }
    }
    let found = claude_code::default_dir()
        .map(|d| claude_code::scan(&d))
        .unwrap_or_default();
    let mut projects: Vec<&str> = found.iter().map(|f| f.project.as_str()).collect();
    projects.sort();
    projects.dedup();
    SetupView {
        first_run: config.library.root.is_none(),
        key: keys::source(store, "anthropic"),
        keychain_error,
        models: config.models.clone(),
        choices,
        library: config
            .library
            .root
            .as_ref()
            .map(|p| p.display().to_string()),
        default_library: dirs::home_dir().map(|h| h.join("여백").display().to_string()),
        sessions: SessionsView {
            found: found.len(),
            projects: projects.len(),
            enabled: config.import.claude_code,
            imported_turns: index
                .and_then(|i| i.turn_count(claude_code::SOURCE).ok())
                .unwrap_or(0),
        },
    }
}

/// 키를 저장한 결과
#[derive(Debug, Clone, Serialize)]
pub struct KeySaved {
    pub key: KeySource,
    /// 저장은 했지만 알릴 것(연결을 확인하지 못함 등)
    pub note: Option<String>,
}

/// 키 꼴을 보고, 회사에 한 번 확인한 뒤 키체인에 넣는다.
/// 회사가 거절하면(401) 넣지 않는다. 네트워크 문제로 확인하지 못하면 넣고 알린다
pub fn save_key(
    store: &dyn KeyStore,
    raw: &str,
    check: impl Fn(&Secret) -> Result<(), BrainError>,
) -> Result<KeySaved, String> {
    let key = keys::check_anthropic_shape(raw)?;
    let note = match check(&key) {
        Ok(()) => None,
        Err(BrainError::Unauthorized) => {
            return Err(
                "Anthropic이 이 키를 받지 않았습니다. 저장하지 않았습니다. 키를 다시 복사해 주세요"
                    .into(),
            );
        }
        Err(e) => Some(format!(
            "연결을 확인하지 못했습니다({e}). 키는 저장했고, 처음 물을 때 다시 확인합니다"
        )),
    };
    store.set("anthropic", &key).map_err(|e| e.to_string())?;
    Ok(KeySaved {
        key: keys::source(store, "anthropic"),
        note,
    })
}

/// 역할별 모델을 바꾼다. 고를 수 있는 목록 밖이면 꼴(`회사/모델`)만 본다
pub fn save_models(config_path: &Path, models: Models) -> Result<Config, String> {
    for m in [&models.chat, &models.auto, &models.make] {
        yeobaek_brain::proxy::ModelRef::parse(m).map_err(|e| e.to_string())?;
    }
    yeobaek_brain::config::update_at(config_path, &[Change::Models(models)])
}

/// 서재를 고른다: 쓸 수 있는 폴더인지 보고, 하위 폴더를 만들고, 설정에 적는다
pub fn choose_library(
    config_path: &Path,
    path: &Path,
    probe: &dyn Probe,
) -> Result<(Library, Config), String> {
    let lib = Library::open(path, probe)?;
    let config = yeobaek_brain::config::update_at(
        config_path,
        &[Change::LibraryRoot(lib.root().to_path_buf())],
    )?;
    Ok((lib, config))
}

/// Claude Code 대화를 가져오고 가져오기를 켠다(앞으로 앱을 열 때 새 대화를 더 가져온다)
pub fn import_sessions(
    config_path: &Path,
    lib: &Library,
    index: &mut Index,
    dir: &Path,
    now_ms: u64,
) -> Result<(Imported, Config), String> {
    let found = claude_code::scan(dir);
    let r = index.import_claude_code(lib, &found, now_ms);
    let config = yeobaek_brain::config::update_at(config_path, &[Change::ImportClaudeCode(true)])?;
    Ok((r, config))
}

/// 서재 색인 자리(앱 데이터 폴더. 다시 만들 수 있으므로 서재 밖)
pub fn index_path() -> Result<PathBuf, String> {
    Ok(yeobaek_brain::config::data_dir()?.join("index.db"))
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use yeobaek_brain::keys::MemoryKeys;

    use super::*;

    const KEY: &str = "sk-ant-api03-ZZZZsecretZZZZ0123456789";

    /// 9단계 기준: 키는 키체인에만. 돌려주는 값, 오류 문구, 설정 파일 어디에도 키가 없다
    #[test]
    fn key_goes_only_to_the_keychain() {
        let store = MemoryKeys::default();
        // 회사가 거절하면 넣지 않는다
        let e = save_key(&store, KEY, |_| Err(BrainError::Unauthorized)).unwrap_err();
        assert!(!e.contains("ZZZZ"), "{e}");
        assert_eq!(store.get("anthropic").unwrap(), None);
        // 꼴이 틀리면 확인도 하지 않는다
        let e = save_key(&store, "sk-wrong-ZZZZ", |_| panic!("부르지 않는다")).unwrap_err();
        assert!(!e.contains("ZZZZ"), "{e}");
        // 네트워크 문제면 넣고 알린다
        let saved = save_key(&store, &format!(" {KEY}\n"), |k| {
            assert_eq!(k.expose(), KEY, "앞뒤 공백은 뺀다");
            Err(BrainError::Unavailable("연결 실패".into()))
        })
        .unwrap();
        assert_eq!(saved.key, KeySource::Keychain);
        assert!(saved.note.as_deref().unwrap().contains("연결 실패"));
        let shown = serde_json::to_string(&saved).unwrap();
        assert!(!shown.contains("ZZZZ"), "{shown}");
        assert_eq!(store.get("anthropic").unwrap().unwrap().expose(), KEY);

        let v = view(&Config::default(), &store, None);
        let shown = serde_json::to_string(&v).unwrap();
        assert!(!shown.contains("ZZZZ"), "{shown}");
        assert_eq!(v.key, KeySource::Keychain);
        assert!(v.first_run);
    }

    struct Local;
    impl Probe for Local {
        fn home(&self) -> Option<PathBuf> {
            Some("/nowhere-home".into())
        }
        fn exists(&self, p: &Path) -> bool {
            p.exists()
        }
        fn is_file(&self, p: &Path) -> bool {
            p.is_file()
        }
        fn names(&self, dir: &Path) -> Vec<OsString> {
            std::fs::read_dir(dir)
                .map(|it| it.flatten().map(|e| e.file_name()).collect())
                .unwrap_or_default()
        }
        fn network_fs(&self, _p: &Path) -> Option<String> {
            None
        }
        fn env(&self, _k: &str) -> Option<PathBuf> {
            None
        }
    }

    #[test]
    fn choosing_a_library_writes_only_the_path_to_the_config() {
        let base = std::env::temp_dir().join(format!("yeobaek-setup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let cfg = base.join("cfg/yeobaek/config.toml");
        std::fs::create_dir_all(base.join("동기화")).unwrap();
        std::fs::write(base.join("동기화/.stfolder"), "").unwrap();

        let e = choose_library(&cfg, &base.join("동기화/여백"), &Local)
            .err()
            .unwrap();
        assert!(e.contains("Syncthing"), "{e}");
        assert!(!cfg.exists(), "거부하면 설정을 쓰지 않는다");

        let (lib, config) = choose_library(&cfg, &base.join("여백"), &Local).unwrap();
        assert!(lib.root().join("글").is_dir());
        assert_eq!(
            config.library.root.as_deref(),
            Some(base.join("여백").as_path())
        );
        assert!(!view(&config, &MemoryKeys::default(), None).first_run);

        let models = Models {
            chat: "anthropic/claude-haiku-5-5".into(),
            ..Models::default()
        };
        let config = save_models(&cfg, models.clone()).unwrap();
        assert_eq!(config.models, models);
        assert_eq!(
            config.library.root.as_deref(),
            Some(base.join("여백").as_path())
        );
        assert!(
            save_models(
                &cfg,
                Models {
                    make: "opus".into(),
                    ..models
                }
            )
            .is_err()
        );
        std::fs::remove_dir_all(&base).unwrap();
    }
}
