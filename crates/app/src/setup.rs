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

/// 늘 고를 수 있는 모델. OpenAI·Google은 키가 있을 때 회사에서 받은 목록을, Claude Code는 명령이 있을 때 더한다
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

/// Claude Code CLI로 고를 수 있는 것: (모델, 설명)
pub const CLI_CHOICES: [(&str, &str); 4] = [
    ("default", "로그인한 계정의 기본 모델"),
    ("opus", "opus"),
    ("sonnet", "sonnet"),
    ("haiku", "haiku"),
];

/// 회사 하나의 키 상태(키 자체는 없다)
#[derive(Debug, Clone, Serialize)]
pub struct ProviderKey {
    pub provider: String,
    pub name: String,
    pub source: KeySource,
    /// 입력칸에 보일 키 머리(예: `sk-ant-…`)
    pub placeholder: String,
}

/// 첫 실행 화면이 그릴 것
#[derive(Debug, Clone, Serialize)]
pub struct SetupView {
    /// 서재를 아직 고르지 않았다
    pub first_run: bool,
    /// 켤 때 설정 파일에서 읽지 못한 것(있으면). [`view`]는 비워 둔다
    pub config_error: Option<String>,
    /// 회사마다 키가 어디서 오나(키 자체는 보내지 않는다)
    pub keys: Vec<ProviderKey>,
    /// 키체인을 열지 못한 까닭(있으면)
    pub keychain_error: Option<String>,
    pub models: Models,
    pub choices: Vec<Choice>,
    /// 사진 역할로 고를 수 있는 그림 모델(설정된 것만. 회사 목록은 `model_choices` 명령이 받는다)
    pub images: Vec<Choice>,
    pub library: Option<String>,
    /// 서재 기본값(`~/여백`)
    pub default_library: Option<String>,
    pub sessions: SessionsView,
    /// 쓰는 화면의 글씨
    pub editor: yeobaek_brain::config::Editor,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct SessionsView {
    /// 이 컴퓨터에서 찾은 Claude Code 대화 수
    pub found: usize,
    /// 그 대화들의 프로젝트 수
    pub projects: usize,
    /// 가져오기를 켰다
    pub enabled: bool,
    /// 색인이 바빠 아직 세지 못했으면 없음
    #[serde(flatten)]
    pub counts: Option<Counts>,
}

/// 가져온 대화를 센 것
#[derive(Debug, Clone, Default, Serialize)]
pub struct Counts {
    /// 이미 가져온 말 수
    pub imported_turns: usize,
    /// 가져온 대화 가운데 원래 기록이 사라진 수(지우면 다시 가져올 수 없다)
    pub only_copies: usize,
}

impl Counts {
    pub fn of(index: Option<&Index>) -> Self {
        let Some(i) = index else {
            return Self::default();
        };
        let source = claude_code::SOURCE;
        Self {
            imported_turns: i.turn_count(source).unwrap_or(0),
            only_copies: i.only_copies(source).unwrap_or(0),
        }
    }
}

fn choice(id: impl Into<String>, label: impl Into<String>) -> Choice {
    Choice {
        id: id.into(),
        label: label.into(),
    }
}

/// 네트워크 없이 아는 목록: 고정 모델과 설정 파일에 적힌 모델
fn base_choices(models: &Models) -> Vec<Choice> {
    let mut choices: Vec<Choice> = CHOICES.iter().map(|(id, l)| choice(*id, *l)).collect();
    // 설정 파일에 손으로 적었거나 전에 고른 모델도 남긴다
    for m in [&models.chat, &models.auto, &models.make] {
        if !choices.iter().any(|c| &c.id == m) {
            choices.push(choice(m.clone(), format!("{m} · 지금 설정")));
        }
    }
    choices
}

/// 고를 수 있는 모델 전체. 회사 목록을 받느라 몇 초 걸릴 수 있다(화면을 막지 않게 따로 부른다)
#[derive(Debug, Clone, Serialize)]
pub struct ChoicesView {
    pub choices: Vec<Choice>,
    /// 그림 모델(사진 역할). 키를 넣은 회사의 목록에서
    pub images: Vec<Choice>,
    /// 목록을 받지 못한 회사와 까닭
    pub notes: Vec<String>,
}

pub fn choices(
    models: &Models,
    store: &dyn KeyStore,
    list: impl Fn(&str) -> Result<(Vec<String>, Vec<String>), BrainError>,
    cli: bool,
) -> ChoicesView {
    let mut images = Vec::new();
    let mut out = CHOICES
        .iter()
        .map(|(id, l)| choice(*id, *l))
        .collect::<Vec<_>>();
    let mut notes = Vec::new();
    for (provider, name, _) in keys::PROVIDERS.iter().filter(|(p, _, _)| *p != "anthropic") {
        if !matches!(store.get(provider), Ok(Some(_))) {
            continue;
        }
        match list(provider) {
            Ok((names, pictures)) => {
                out.extend(
                    names
                        .into_iter()
                        .map(|m| choice(format!("{provider}/{m}"), format!("{name} · {m}"))),
                );
                images.extend(
                    pictures
                        .into_iter()
                        .map(|m| choice(format!("{provider}/{m}"), format!("{name} · {m}"))),
                );
            }
            Err(e) => notes.push(format!("{name} 모델 목록을 받지 못했습니다({e})")),
        }
    }
    if cli {
        out.extend(CLI_CHOICES.iter().map(|(m, l)| {
            choice(
                format!("{}/{m}", yeobaek_brain::cli::PROVIDER),
                format!("Claude Code · {l}"),
            )
        }));
    }
    for c in base_choices(models) {
        if !out.iter().any(|o| o.id == c.id) {
            out.push(c);
        }
    }
    for c in base_images(models) {
        if !images.iter().any(|o| o.id == c.id) {
            images.push(c);
        }
    }
    ChoicesView {
        choices: out,
        images,
        notes,
    }
}

/// 네트워크 없이 아는 그림 모델: 지금 설정된 것뿐
fn base_images(models: &Models) -> Vec<Choice> {
    let p = models.photo.trim();
    if p.is_empty() {
        Vec::new()
    } else {
        vec![choice(p, format!("{p} · 지금 설정"))]
    }
}

pub fn view(config: &Config, store: &dyn KeyStore, counts: Option<Counts>) -> SetupView {
    let keychain_error = store.get("anthropic").err().map(|e| e.to_string());
    let choices = base_choices(&config.models);
    let images = base_images(&config.models);
    let found = claude_code::default_dir()
        .map(|d| claude_code::scan(&d))
        .unwrap_or_default();
    let mut projects: Vec<&str> = found.iter().map(|f| f.project.as_str()).collect();
    projects.sort();
    projects.dedup();
    SetupView {
        first_run: config.library.root.is_none(),
        config_error: None,
        keys: keys::PROVIDERS
            .iter()
            .map(|(p, name, head)| ProviderKey {
                provider: p.to_string(),
                name: name.to_string(),
                source: keys::source(store, p),
                placeholder: format!("{head}…"),
            })
            .collect(),
        keychain_error,
        models: config.models.clone(),
        editor: config.editor.clone(),
        choices,
        images,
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
            counts,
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

/// 회사에 키를 한 번 확인한다
pub fn check_key(provider: &str, key: &Secret) -> Result<(), BrainError> {
    match provider {
        "anthropic" => yeobaek_brain::anthropic::check_key(key),
        "openai" => yeobaek_brain::openai::check_key(key),
        "google" => yeobaek_brain::google::check_key(key),
        _ => Err(BrainError::Unavailable(
            "키를 넣을 수 없는 회사입니다".into(),
        )),
    }
}

/// 키체인 키로 회사의 모델 목록을 받는다
/// 키체인 키로 회사의 모델 목록을 받는다: (글 모델, 그림 모델)
pub fn list_models(
    provider: &str,
    store: &dyn KeyStore,
) -> Result<(Vec<String>, Vec<String>), BrainError> {
    match provider {
        "openai" => yeobaek_brain::openai::list_models(store),
        "google" => yeobaek_brain::google::list_models(store),
        _ => Ok((Vec::new(), Vec::new())),
    }
}

/// 키 꼴을 보고, 회사에 한 번 확인한 뒤 키체인에 넣는다.
/// 회사가 거절하면(401) 넣지 않는다. 네트워크 문제로 확인하지 못하면 넣고 알린다
pub fn save_key(
    store: &dyn KeyStore,
    provider: &str,
    raw: &str,
    check: impl Fn(&Secret) -> Result<(), BrainError>,
) -> Result<KeySaved, String> {
    let key = keys::check_shape(provider, raw)?;
    let name = keys::PROVIDERS
        .iter()
        .find(|(p, _, _)| *p == provider)
        .map_or(provider, |(_, n, _)| n);
    let note = match check(&key) {
        Ok(()) => None,
        Err(BrainError::Unauthorized) => {
            return Err(format!(
                "{name}이(가) 이 키를 받지 않았습니다. 저장하지 않았습니다. 키를 다시 복사해 주세요"
            ));
        }
        Err(e) => Some(format!(
            "연결을 확인하지 못했습니다({e}). 키는 저장했고, 처음 물을 때 다시 확인합니다"
        )),
    };
    store.set(provider, &key).map_err(|e| e.to_string())?;
    Ok(KeySaved {
        key: keys::source(store, provider),
        note,
    })
}

/// 역할별 모델을 바꾼다. 고를 수 있는 목록 밖이면 꼴(`회사/모델`)만 본다
pub fn save_models(config_path: &Path, models: Models) -> Result<Config, String> {
    for m in [&models.chat, &models.auto, &models.make] {
        yeobaek_brain::proxy::ModelRef::parse(m).map_err(|e| e.to_string())?;
    }
    // 사진은 고르지 않아도 된다
    if !models.photo.trim().is_empty() {
        yeobaek_brain::proxy::ModelRef::parse(&models.photo).map_err(|e| e.to_string())?;
    }
    yeobaek_brain::config::update_at(config_path, &[Change::Models(models)])
}

/// 쓰는 화면의 글씨를 저장한다. 범위 밖 숫자는 맞추고, 글꼴 이름이 이상하면 거절한다
pub fn save_editor(
    config_path: &Path,
    editor: &yeobaek_brain::config::Editor,
) -> Result<Config, String> {
    let e = editor.checked()?;
    yeobaek_brain::config::update_at(config_path, &[Change::Editor(e)])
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

/// 가져오기를 끈다(앞으로 앱을 열 때 새 대화를 가져오지 않는다)
pub fn stop_import(config_path: &Path) -> Result<Config, String> {
    yeobaek_brain::config::update_at(config_path, &[Change::ImportClaudeCode(false)])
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
        let e = save_key(&store, "anthropic", KEY, |_| Err(BrainError::Unauthorized)).unwrap_err();
        assert!(!e.contains("ZZZZ"), "{e}");
        assert_eq!(store.get("anthropic").unwrap(), None);
        // 꼴이 틀리면 확인도 하지 않는다
        let e = save_key(&store, "anthropic", "sk-wrong-ZZZZ", |_| {
            panic!("부르지 않는다")
        })
        .unwrap_err();
        assert!(!e.contains("ZZZZ"), "{e}");
        // 네트워크 문제면 넣고 알린다
        let saved = save_key(&store, "anthropic", &format!(" {KEY}\n"), |k| {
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
        assert_eq!(v.keys[0].source, KeySource::Keychain);
        assert_eq!(v.keys[1].source, KeySource::Missing);
        assert!(v.first_run);
    }

    /// 10-6: 다른 회사 키도 그 회사 칸에만 들어가고, 목록은 키가 있는 회사만 받는다
    #[test]
    fn other_providers_keys_and_choices() {
        const OPENAI: &str = "sk-proj-ZZZZsecretZZZZ0123456789";
        let store = MemoryKeys::default();
        // Anthropic 키를 OpenAI 칸에 넣으면 막는다
        assert!(save_key(&store, "openai", KEY, |_| Ok(())).is_err());
        let saved = save_key(&store, "openai", OPENAI, |_| Ok(())).unwrap();
        assert_eq!(saved.key, KeySource::Keychain);
        assert_eq!(store.get("openai").unwrap().unwrap().expose(), OPENAI);
        assert_eq!(store.get("anthropic").unwrap(), None);

        let asked = std::sync::Mutex::new(Vec::new());
        let c = choices(
            &Models::default(),
            &store,
            |p| {
                asked.lock().unwrap().push(p.to_string());
                Ok((vec!["gpt-x".into()], vec!["gpt-image-x".into()]))
            },
            true,
        );
        assert_eq!(
            *asked.lock().unwrap(),
            ["openai"],
            "키가 없는 Google은 묻지 않는다"
        );
        let ids: Vec<&str> = c.choices.iter().map(|c| c.id.as_str()).collect();
        assert!(ids.contains(&"openai/gpt-x"));
        assert!(ids.contains(&"claude-code/default"));
        assert!(ids.contains(&"anthropic/claude-opus-5-5"));
        assert!(
            !ids.contains(&"openai/gpt-image-x"),
            "그림 모델은 글 역할에 없다"
        );
        assert_eq!(c.images[0].id, "openai/gpt-image-x");
        let shown = serde_json::to_string(&c).unwrap();
        assert!(!shown.contains("ZZZZ"), "{shown}");

        // 목록을 못 받으면 까닭만 알리고, CLI가 없으면 넣지 않는다
        let c = choices(
            &Models::default(),
            &store,
            |_| Err(BrainError::Unauthorized),
            false,
        );
        assert_eq!(c.notes.len(), 1);
        assert!(!c.choices.iter().any(|c| c.id.starts_with("claude-code/")));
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
        // 글씨: 맞춘 값이 저장되고 서재는 그대로. 이상한 글꼴 이름은 쓰지 않는다
        let wide = yeobaek_brain::config::Editor {
            font: "serif".into(),
            width: 5000,
            ..Default::default()
        };
        let c = save_editor(&cfg, &wide).unwrap();
        assert_eq!((c.editor.font.as_str(), c.editor.width), ("serif", 1200));
        assert!(c.library.root.is_some());
        assert_eq!(view(&c, &MemoryKeys::default(), None).editor.width, 1200);
        let bad = yeobaek_brain::config::Editor {
            font: "x; background: url(a)".into(),
            ..Default::default()
        };
        assert!(save_editor(&cfg, &bad).is_err());
        assert_eq!(
            yeobaek_brain::config::update_at(&cfg, &[])
                .unwrap()
                .editor
                .font,
            "serif"
        );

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
