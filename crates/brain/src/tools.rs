//! Claude Code 말고 다른 CLI: Codex, Gemini CLI, 사용자가 직접 적은 명령.
//!
//! - 셸을 거치지 않는다. 글은 표준 입력으로 넘긴다(직접 적은 명령에 `{prompt}`가 있으면 그 자리의 인자로).
//! - 빈 임시 폴더에서 부른다. 인증 파일은 읽지 않는다. 인증은 CLI가 스스로 한다.
//! - Codex: 읽기 전용이고, 명령 실행·브라우저·MCP 같은 기능을 끈다. 사용자의 설정 파일을 불러오지 않는다.
//! - Gemini CLI: 정책 파일로 모든 도구를 막고 MCP와 확장을 뺀다.
//! - 직접 적은 명령: 그 CLI가 무엇을 할 수 있는지 여백은 모른다. 화면에서 그렇게 알린다.
//! - 웹 검색은 시키지 않는다. 찾는 일은 앱이 한다([`crate::lookup`]).
//! - CLI가 낸 오류 글은 옮기지 않는다. 낱말로 까닭만 가른다.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{OnceLock, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::cli::{TempDir, command, find};
use crate::engine::{Backend, Call, Raw};
use crate::{BrainError, Usage};

pub const CODEX: &str = "codex";
pub const GEMINI: &str = "gemini-cli";
const TIMEOUT: Duration = Duration::from_secs(300);
/// 답을 다 낸 CLI가 스스로 끝나기를 이만큼 기다린다
const FINISH: Duration = Duration::from_secs(5);
const MAX_OUTPUT: u64 = 20 * 1024 * 1024;

fn unavailable(s: impl Into<String>) -> BrainError {
    BrainError::Unavailable(s.into())
}

/// PATH와 흔한 설치 자리에서 찾는다. 없으면 `None`
pub fn locate(names: &[&str]) -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let home = dirs::home_dir();
    names
        .iter()
        .find_map(|n| find(n, std::env::split_paths(&path), home.as_deref()))
}

fn codex() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("YEOBAEK_CODEX") {
        return Some(p.into());
    }
    locate(if cfg!(windows) {
        &["codex.exe", "codex.cmd"]
    } else {
        &["codex"]
    })
}

fn gemini() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("YEOBAEK_GEMINI") {
        return Some(p.into());
    }
    locate(if cfg!(windows) {
        &["gemini.exe", "gemini.cmd"]
    } else {
        &["gemini"]
    })
}

/// 아는 CLI가 있는 폴더. 찾지 못했으면 `None`
pub fn folder_of(id: &str) -> Option<PathBuf> {
    let program = match id {
        CODEX => codex()?,
        GEMINI => gemini()?,
        crate::cli::PROVIDER => crate::cli::program(),
        _ => return None,
    };
    let dir = program.parent()?;
    dir.is_absolute().then(|| dir.to_path_buf())
}

/// CLI가 이 컴퓨터에서 어떤가
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// 명령을 찾지 못했다
    Missing,
    /// 깔려 있지만 로그인하지 않았다
    LoggedOut,
    /// 깔려 있다. 로그인했는지 물어볼 길이 없다
    Installed,
    Ready,
}

pub fn codex_state() -> State {
    codex().map_or(State::Missing, |p| state_of_codex(&p))
}

fn state_of_codex(program: &Path) -> State {
    // 로그인했으면 0, 아니면 1로 끝난다
    match ask(program, &["login", "status"]) {
        Some((0, _)) => State::Ready,
        Some((1, _)) => State::LoggedOut,
        Some(_) => State::Installed,
        None => State::Missing,
    }
}

pub fn gemini_state() -> State {
    match gemini() {
        // 로그인 상태를 알려 주는 명령이 없다. 인증 파일은 읽지 않는다
        Some(p) if ask(&p, &["--version"]).is_some_and(|(code, _)| code == 0) => State::Installed,
        _ => State::Missing,
    }
}

/// 짧은 명령 하나의 종료 값과 표준 출력. 10초 안에 끝나지 않으면 `None`
pub(crate) fn ask(program: &Path, args: &[&str]) -> Option<(i32, String)> {
    let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    let mut out = String::new();
    let code = run(
        Run {
            program,
            args: &args,
            env: &[],
            dir: &std::env::temp_dir(),
            input: String::new(),
            timeout: Duration::from_secs(10),
        },
        |l| {
            out.push_str(l);
            out.push('\n');
            None
        },
    )
    .ok()?;
    Some((code?, out))
}

struct Run<'a> {
    program: &'a Path,
    args: &'a [String],
    env: &'a [(&'a str, PathBuf)],
    dir: &'a Path,
    input: String,
    timeout: Duration,
}

/// 부르고 줄마다 `line`에 넘긴다. `line`이 까닭을 돌려주면 거기서 끊는다. 종료 값을 돌려준다
fn run(
    r: Run,
    mut line: impl FnMut(&str) -> Option<BrainError>,
) -> Result<Option<i32>, BrainError> {
    let mut c = command(r.program);
    // npm으로 깐 CLI는 겉의 node가 진짜 프로그램을 다시 띄운다. 끊을 때 함께 끊으려고 무리를 따로 만든다
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut c, 0);
    let mut child = c
        .args(r.args)
        .envs(r.env.iter().map(|(k, v)| (k, v)))
        .current_dir(r.dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| {
            unavailable(if e.kind() == std::io::ErrorKind::NotFound {
                "명령을 찾지 못했습니다. 설정의 \u{201c}AI 연결\u{201d}에서 봐 주세요"
            } else {
                "명령을 실행하지 못했습니다"
            })
        })?;
    if let Some(mut stdin) = child.stdin.take() {
        let input = r.input;
        thread::spawn(move || {
            let _ = stdin.write_all(input.as_bytes());
        });
    }
    let stdout = child.stdout.take().expect("stdout");
    let (tx, rx) = mpsc::channel::<String>();
    thread::spawn(move || {
        let mut read = BufReader::new(stdout.take(MAX_OUTPUT));
        let mut buf = Vec::new();
        while matches!(read.read_until(b'\n', &mut buf), Ok(n) if n > 0) {
            let l = String::from_utf8_lossy(&buf);
            if tx.send(l.trim_end_matches(['\n', '\r']).into()).is_err() {
                break;
            }
            buf.clear();
        }
    });
    let deadline = Instant::now() + r.timeout;
    loop {
        match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(l) => {
                if let Some(why) = line(&l) {
                    stop(child);
                    return Err(why);
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                stop(child);
                return Err(unavailable("시간 초과"));
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    let end = Instant::now() + FINISH;
    loop {
        match child.try_wait() {
            Ok(Some(s)) => return Ok(s.code()),
            Ok(None) if Instant::now() < end => thread::sleep(Duration::from_millis(20)),
            _ => {
                stop(child);
                return Ok(None);
            }
        }
    }
}

/// 띄운 프로세스와 그것이 띄운 것까지 끊는다. 아직 거두지 않은 자식이라 번호가 다른 프로세스의 것일 수 없다
fn stop(mut child: Child) {
    let id = child.id();
    #[cfg(unix)]
    let tree = Command::new("/bin/kill")
        .args(["-KILL", "--", &format!("-{id}")])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    #[cfg(windows)]
    let tree = command(Path::new("taskkill"))
        .args(["/T", "/F", "/PID", &id.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let _ = tree;
    let _ = child.kill();
    let _ = child.wait();
}

/// 답 모양을 지시문에 적는다(구조화 출력을 받지 않거나 못 본 척하는 곳도 있다)
pub(crate) fn shape_note(schema: &Value) -> String {
    format!(
        "\n\n답의 모양: 아래 JSON 스키마에 맞는 JSON 하나만 낸다. 앞뒤에 다른 글이나 코드 울타리를 붙이지 않는다.\n{schema}"
    )
}

/// 답을 다듬는다: 생각하는 모델이 앞에 붙이는 `<think>` 부분을 떼고, JSON을 바랐으면 그것만 뽑는다.
/// 뽑은 JSON은 부르는 쪽이 엄격하게 읽는다
pub(crate) fn answer(text: &str, json: bool) -> String {
    let t = text.trim();
    let t = match t.strip_prefix("<think>") {
        Some(rest) => rest.split_once("</think>").map_or("", |(_, a)| a).trim(),
        None => t,
    };
    if !json {
        return t.to_string();
    }
    t.match_indices('{')
        .find_map(|(i, _)| {
            let mut v = serde_json::Deserializer::from_str(&t[i..]).into_iter::<Value>();
            v.next()?.ok()
        })
        .map_or_else(|| t.to_string(), |v| v.to_string())
}

/// 토큰 수를 알려 주지 않는 AI: 글자로 어림한다(한글 등은 한 글자에 하나, 영문은 네 글자에 하나).
/// 하루 한도가 걸리도록 적게 잡지 않는다
pub(crate) fn guess(sent: &str, got: &str) -> Usage {
    let n = |s: &str| {
        let (mut ascii, mut other) = (0u64, 0u64);
        for c in s.chars() {
            if c.is_ascii() {
                ascii += 1;
            } else {
                other += 1;
            }
        }
        other + ascii.div_ceil(4)
    };
    Usage {
        input: n(sent),
        output: n(got),
        ..Default::default()
    }
}

/// CLI가 낸 오류 글에서 까닭만 가른다. 글은 옮기지 않는다
fn why(name: &str, login: &str, text: &str) -> BrainError {
    let t = text.to_lowercase();
    let has = |w: &[&str]| w.iter().any(|w| t.contains(w));
    if has(&[
        "waiting for network",
        "enotfound",
        "econnrefused",
        "etimedout",
    ]) {
        unavailable(format!(
            "{name}가 연결하지 못했습니다. 인터넷 연결을 봐 주세요"
        ))
    } else if has(&[
        "usage limit",
        "rate limit",
        "429",
        "quota",
        "resource_exhausted",
    ]) {
        BrainError::Blocked(format!(
            "{name} 사용량 한도에 닿았습니다. 잠시 뒤에 다시 해 주세요"
        ))
    } else if has(&[
        "401",
        "unauthorized",
        "not logged in",
        "auth",
        "sign in",
        "log in",
    ]) {
        BrainError::Blocked(format!(
            "{name}에 로그인해 주세요. 설정의 \u{201c}AI 연결\u{201d}에서 할 수 있습니다(터미널에서는 {login})"
        ))
    } else if has(&["model"]) {
        unavailable(format!(
            "{name}가 고른 모델을 쓰지 못했습니다. 설정에서 다른 모델을 골라 주세요"
        ))
    } else {
        unavailable(format!("{name}가 답하지 못했습니다. 최신판인지 봐 주세요"))
    }
}

fn folder() -> Result<TempDir, BrainError> {
    TempDir::new("cli").map_err(|_| unavailable("임시 폴더를 만들지 못했습니다"))
}

fn put(dir: &TempDir, name: &str, text: &str) -> Result<PathBuf, BrainError> {
    let p = dir.path().join(name);
    std::fs::write(&p, text).map_err(|_| unavailable("임시 파일을 쓰지 못했습니다"))?;
    Ok(p)
}

/// Codex에서 끄는 기능. 판마다 있는 기능이 달라, 그 판이 아는 것만 끈다(모르는 이름이면 실행을 거절한다)
const CODEX_OFF: [&str; 19] = [
    "apps",
    "browser_use",
    "browser_use_external",
    "code_mode_host",
    "computer_use",
    "goals",
    "hooks",
    "image_generation",
    "in_app_browser",
    "memories",
    "multi_agent",
    "plugins",
    "remote_plugin",
    "shell_tool",
    "skill_mcp_dependency_install",
    "sleep_tool",
    "tool_suggest",
    "unified_exec",
    "view_image",
];

pub struct Codex {
    program: PathBuf,
    model: String,
    timeout: Duration,
    off: Option<Vec<&'static str>>,
    spent: Usage,
}

impl Codex {
    /// `model`이 "default"면 Codex가 정한 모델을 쓴다
    pub fn new(model: &str) -> Self {
        Self::with(codex().unwrap_or(CODEX.into()), model, TIMEOUT)
    }

    fn with(program: PathBuf, model: &str, timeout: Duration) -> Self {
        Self {
            program,
            model: model.into(),
            timeout,
            off: None,
            spent: Usage::default(),
        }
    }

    fn off(&mut self) -> Result<Vec<&'static str>, BrainError> {
        if let Some(o) = &self.off {
            return Ok(o.clone());
        }
        // 목록을 받지 못하면 부르지 않는다: 도구를 막았는지 모르는 채로 글을 넘기지 않는다
        let (_, list) = ask(&self.program, &["features", "list"])
            .filter(|(code, _)| *code == 0)
            .ok_or_else(|| {
                unavailable("Codex를 실행하지 못했습니다. 최신판으로 설치되어 있는지 봐 주세요")
            })?;
        let known: Vec<&str> = list
            .lines()
            .filter_map(|l| l.split_whitespace().next())
            .collect();
        let off: Vec<&'static str> = CODEX_OFF
            .into_iter()
            .filter(|f| known.contains(f))
            .collect();
        if !off.contains(&"shell_tool") {
            return Err(unavailable(
                "이 판의 Codex에서는 명령 실행을 끌 수 없어 쓰지 않습니다. 최신판으로 올려 주세요",
            ));
        }
        self.off = Some(off.clone());
        Ok(off)
    }
}

impl Backend for Codex {
    fn name(&self) -> &str {
        CODEX
    }

    fn model(&self) -> &str {
        &self.model
    }

    fn run(&mut self, call: &Call) -> Result<Raw, BrainError> {
        self.spent = Usage::default();
        let off = self.off()?;
        let dir = folder()?;
        let system = put(&dir, "system.md", &call.system)?;
        let mut args: Vec<String> = [
            "exec",
            "--json",
            "--ephemeral",
            "--skip-git-repo-check",
            "--ignore-user-config",
            "--ignore-rules",
            "-s",
            "read-only",
            "--color",
            "never",
            "--web-search",
            "disabled",
            "-c",
            "project_doc_max_bytes=0",
        ]
        .map(String::from)
        .into();
        args.push("-c".into());
        // TOML 글자열로 적는다(윈도 경로의 역빗금 때문에)
        args.push(format!(
            "model_instructions_file={}",
            Value::from(system.to_string_lossy())
        ));
        for f in off {
            args.extend(["--disable".into(), f.into()]);
        }
        if let Some((_, schema)) = &call.schema {
            let p = put(&dir, "schema.json", &schema.to_string())?;
            args.extend(["--output-schema".into(), p.to_string_lossy().into()]);
        }
        if self.model != "default" && !self.model.is_empty() {
            args.extend(["-m".into(), self.model.clone()]);
        }
        args.push("-".into());
        let mut read = Codexed::default();
        let ran = run(
            Run {
                program: &self.program,
                args: &args,
                env: &[],
                dir: dir.path(),
                input: call.user.clone(),
                timeout: self.timeout,
            },
            |l| read.line(l),
        );
        self.spent = read.usage;
        let code = ran?;
        if code != Some(0) || read.text.is_none() {
            // 로그인하지 않았으면 까닭을 표준 오류로만 말한다
            if read.error.is_empty() && state_of_codex(&self.program) == State::LoggedOut {
                read.error = "not logged in".into();
            }
            return Err(why("Codex", "codex login", &read.error));
        }
        Ok(Raw {
            text: answer(&read.text.unwrap_or_default(), call.schema.is_some()),
            usage: read.usage,
            ..Default::default()
        })
    }

    fn spent(&mut self) -> Usage {
        std::mem::take(&mut self.spent)
    }
}

/// `codex exec --json`의 줄
#[derive(Default)]
struct Codexed {
    text: Option<String>,
    error: String,
    usage: Usage,
}

impl Codexed {
    fn line(&mut self, l: &str) -> Option<BrainError> {
        let v: Value = serde_json::from_str(l).ok()?;
        match v["type"].as_str()? {
            "item.completed" if v["item"]["type"] == "agent_message" => {
                self.text = v["item"]["text"].as_str().map(String::from);
            }
            "turn.completed" => {
                let n = |k: &str| v["usage"][k].as_u64().unwrap_or(0);
                self.usage.add(&Usage {
                    input: n("input_tokens"),
                    output: n("output_tokens"),
                    cache_read: n("cached_input_tokens"),
                    ..Default::default()
                });
            }
            "turn.failed" | "error" => {
                let m = v["error"]["message"].as_str().or(v["message"].as_str());
                self.error = m.unwrap_or("").to_string();
                // 연결이 없으면 끝없이 기다린다
                if self.error.contains("waiting for network") {
                    return Some(why("Codex", "codex login", &self.error));
                }
            }
            _ => {}
        }
        None
    }
}

/// 모든 도구를 막는다
const GEMINI_POLICY: &str = "[[rule]]\ntoolName = \"*\"\ndecision = \"deny\"\npriority = 999\n";

pub struct Gemini {
    program: PathBuf,
    model: String,
    timeout: Duration,
    spent: Usage,
}

impl Gemini {
    pub fn new(model: &str) -> Self {
        Self::with(gemini().unwrap_or("gemini".into()), model, TIMEOUT)
    }

    fn with(program: PathBuf, model: &str, timeout: Duration) -> Self {
        Self {
            program,
            model: model.into(),
            timeout,
            spent: Usage::default(),
        }
    }
}

impl Backend for Gemini {
    fn name(&self) -> &str {
        GEMINI
    }

    fn model(&self) -> &str {
        &self.model
    }

    fn run(&mut self, call: &Call) -> Result<Raw, BrainError> {
        self.spent = Usage::default();
        // 지시문과 정책은 작업 폴더 밖에 둔다(작업 폴더의 파일 목록이 함께 간다)
        let (files, dir) = (folder()?, folder()?);
        let mut system = call.system.clone();
        if let Some((_, schema)) = &call.schema {
            system.push_str(&shape_note(schema));
        }
        let policy = put(&files, "policy.toml", GEMINI_POLICY)?;
        let env = [("GEMINI_SYSTEM_MD", put(&files, "system.md", &system)?)];
        let mut args: Vec<String> = [
            "-o",
            "json",
            "--skip-trust",
            "--approval-mode",
            "default",
            "--allowed-mcp-server-names",
            "none",
            "-e",
            "none",
            "--policy",
        ]
        .map(String::from)
        .into();
        args.push(policy.to_string_lossy().into());
        if self.model != "default" && !self.model.is_empty() {
            args.extend(["-m".into(), self.model.clone()]);
        }
        args.extend(["-p".into(), String::new()]);
        let mut out = String::new();
        let code = run(
            Run {
                program: &self.program,
                args: &args,
                env: &env,
                dir: dir.path(),
                input: call.user.clone(),
                timeout: self.timeout,
            },
            |l| {
                out.push_str(l);
                out.push('\n');
                None
            },
        )?;
        let v: Value = out
            .find('{')
            .and_then(|i| serde_json::from_str(&out[i..]).ok())
            .unwrap_or_default();
        for m in v["stats"]["models"]
            .as_object()
            .into_iter()
            .flat_map(|m| m.values())
        {
            let n = |k: &str| m["tokens"][k].as_u64().unwrap_or(0);
            self.spent.add(&Usage {
                input: n("prompt"),
                output: n("candidates") + n("thoughts"),
                cache_read: n("cached"),
                ..Default::default()
            });
        }
        // 41: 인증 방법을 정하지 않았거나 로그인이 풀렸다
        if code == Some(41) || v["error"]["code"] == 41 {
            return Err(why("Gemini CLI", "gemini", "auth"));
        }
        match v["response"].as_str() {
            Some(text) if code == Some(0) && !text.trim().is_empty() => Ok(Raw {
                text: answer(text, call.schema.is_some()),
                usage: self.spent,
                ..Default::default()
            }),
            _ => Err(why(
                "Gemini CLI",
                "gemini",
                v["error"]["message"].as_str().unwrap_or(""),
            )),
        }
    }

    fn spent(&mut self) -> Usage {
        std::mem::take(&mut self.spent)
    }
}

/// 명령을 낱말로 나눈다. 따옴표로 묶을 수 있다. 셸이 아니라서 `|`, `>`, `$` 등은 뜻이 없다
pub fn words(command: &str) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    let mut word: Option<String> = None;
    let mut quote: Option<char> = None;
    for c in command.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => word.get_or_insert_default().push(c),
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            None if c.is_whitespace() => out.extend(word.take()),
            None => word.get_or_insert_default().push(c),
        }
    }
    if quote.is_some() {
        return Err("명령의 따옴표가 닫히지 않았습니다".into());
    }
    out.extend(word);
    if out.first().is_none_or(String::is_empty) {
        return Err("명령을 적어 주세요".into());
    }
    if out
        .iter()
        .any(|w| matches!(w.as_str(), "|" | ">" | ">>" | "<" | "&&" | "||" | ";"))
    {
        return Err("명령 하나만 적을 수 있습니다. |, >, && 같은 셸 기호는 쓸 수 없습니다".into());
    }
    Ok(out)
}

/// 사용자가 직접 적은 명령. 모델은 명령이 정한다
pub struct Custom {
    name: String,
    program: PathBuf,
    args: Vec<String>,
    timeout: Duration,
    spent: Usage,
}

/// 글이 들어갈 자리. 없으면 표준 입력으로 넘긴다
const PROMPT: &str = "{prompt}";

/// 직접 적은 명령의 프로그램을 찾는다
pub fn program_of(command: &str) -> Result<PathBuf, String> {
    let first = words(command)?.remove(0);
    let p = Path::new(&first);
    if p.is_absolute() {
        return if p.is_file() {
            Ok(p.into())
        } else {
            Err(format!("{first} 파일이 없습니다"))
        };
    }
    let tried = [
        first.clone(),
        format!("{first}.exe"),
        format!("{first}.cmd"),
    ];
    let names: Vec<&str> = tried[..if cfg!(windows) { 3 } else { 1 }]
        .iter()
        .map(String::as_str)
        .collect();
    locate(&names).ok_or_else(|| {
        format!(
            "{first} 명령을 찾지 못했습니다. 설치했는지 보거나 /로 시작하는 전체 경로를 적어 주세요"
        )
    })
}

impl Custom {
    pub fn new(name: &str, command: &str) -> Result<Self, BrainError> {
        let program = program_of(command).map_err(BrainError::Blocked)?;
        let args = words(command).map_err(BrainError::Blocked)?.split_off(1);
        Ok(Self {
            name: name.into(),
            program,
            args,
            timeout: TIMEOUT,
            spent: Usage::default(),
        })
    }
}

/// 터미널 색과 커서 움직임을 지운다
fn plain(s: &str) -> String {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        regex::Regex::new(r"\x1b(?:\[[0-?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\)|[@-_])")
            .expect("정규식")
    });
    re.replace_all(s, "").replace('\r', "")
}

impl Backend for Custom {
    fn name(&self) -> &str {
        &self.name
    }

    fn model(&self) -> &str {
        "default"
    }

    fn run(&mut self, call: &Call) -> Result<Raw, BrainError> {
        self.spent = Usage::default();
        let mut text = call.system.clone();
        if let Some((_, schema)) = &call.schema {
            text.push_str(&shape_note(schema));
        }
        text.push_str("\n\n---\n\n");
        text.push_str(&call.user);
        let inline = self.args.iter().any(|a| a.contains(PROMPT));
        let args: Vec<String> = self.args.iter().map(|a| a.replace(PROMPT, &text)).collect();
        let dir = folder()?;
        let mut out = String::new();
        let code = run(
            Run {
                program: &self.program,
                args: &args,
                env: &[],
                dir: dir.path(),
                input: if inline { String::new() } else { text.clone() },
                timeout: self.timeout,
            },
            |l| {
                out.push_str(l);
                out.push('\n');
                None
            },
        )?;
        let got = plain(&out);
        self.spent = guess(&text, &got);
        if code != Some(0) {
            let code = code.map(|c| format!("(종료 값 {c})")).unwrap_or_default();
            return Err(unavailable(format!(
                "\u{201c}{}\u{201d} 명령이 실패했습니다{code}. 터미널에서 같은 명령이 되는지 봐 주세요",
                self.name
            )));
        }
        if got.trim().is_empty() {
            return Err(unavailable(format!(
                "\u{201c}{}\u{201d} 명령이 아무 답도 내지 않았습니다",
                self.name
            )));
        }
        Ok(Raw {
            text: answer(&got, call.schema.is_some()),
            usage: self.spent,
            ..Default::default()
        })
    }

    fn spent(&mut self) -> Usage {
        std::mem::take(&mut self.spent)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::cli::script;

    fn call(schema: bool) -> Call {
        Call {
            system: "지시문".into(),
            user: "사용자 글".into(),
            schema: schema.then(|| ("t", json!({"type": "object"}))),
            search: false,
        }
    }

    fn read(d: &TempDir, f: &str) -> String {
        std::fs::read_to_string(d.path().join(f)).unwrap()
    }

    /// 받은 인자, 표준 입력, 지시문 파일을 적고 정해 둔 줄을 내는 가짜 codex
    fn fake_codex(d: &TempDir, features: &str, lines: &str, code: i32) -> Codex {
        let p = d.path().join("codex");
        let at = d.path().display();
        std::fs::write(d.path().join("features"), features).unwrap();
        std::fs::write(d.path().join("lines"), lines).unwrap();
        script(
            &p,
            format!(
                "#!/bin/sh\nif [ \"$1\" = features ]; then cat '{at}/features'; exit 0; fi\n[ \"$1\" = login ] && exit 1\n\
                 printf '%s\\n' \"$@\" > '{at}/args'\npwd > '{at}/cwd'\ncat > '{at}/stdin'\ncat system.md > '{at}/system'\n\
                 cat '{at}/lines'\nexit {code}\n"
            ),
        );
        Codex::with(p, "default", Duration::from_secs(10))
    }

    const FEATURES: &str =
        "shell_tool   stable  true\nplugins stable true\nfast_mode stable true\n";

    #[test]
    fn codex_runs_read_only_without_tools_or_the_users_config() {
        let d = TempDir::new("codex-test").unwrap();
        let lines = [
            json!({"type": "thread.started"}),
            json!({"type": "item.completed", "item": {"type": "error", "message": "경고"}}),
            json!({"type": "item.completed", "item": {"type": "agent_message", "text": "{\"a\":1}"}}),
            json!({"type": "turn.completed", "usage": {"input_tokens": 11, "cached_input_tokens": 3, "output_tokens": 2}}),
        ]
        .map(|l| l.to_string() + "\n")
        .concat();
        let mut c = fake_codex(&d, FEATURES, &lines, 0);
        let raw = c.run(&call(true)).unwrap();
        assert_eq!(raw.text, "{\"a\":1}");
        assert_eq!(
            (raw.usage.input, raw.usage.cache_read, raw.usage.output),
            (11, 3, 2)
        );
        let args = read(&d, "args");
        for want in [
            "--ignore-user-config",
            "--ignore-rules",
            "-s\nread-only",
            "--web-search\ndisabled",
            "--disable\nshell_tool",
            "--disable\nplugins",
            "--output-schema",
        ] {
            assert!(args.contains(want), "{want}: {args}");
        }
        assert!(
            !args.contains("browser_use"),
            "그 판이 모르는 기능은 말하지 않는다"
        );
        assert!(!args.contains("사용자 글"), "글은 인자로 넘기지 않는다");
        assert_eq!(read(&d, "stdin"), "사용자 글");
        assert_eq!(read(&d, "system"), "지시문");
        assert!(
            !Path::new(read(&d, "cwd").trim()).exists(),
            "작업 폴더는 끝나면 지운다"
        );
    }

    #[test]
    fn codex_that_cannot_turn_off_commands_is_not_used() {
        let d = TempDir::new("codex-old").unwrap();
        let e = fake_codex(&d, "plugins stable true\n", "", 0)
            .run(&call(false))
            .unwrap_err();
        assert!(e.to_string().contains("명령 실행을 끌 수 없어"), "{e}");
        assert!(!d.path().join("args").exists(), "글을 넘기지 않았다");
    }

    #[test]
    fn failures_say_what_to_do_without_the_cli_text() {
        for (m, blocked, says) in [
            ("unexpected status 401 SECRET", true, "codex login"),
            ("You've hit your usage limit. SECRET", true, "한도"),
            (
                "Reconnecting... waiting for network (SECRET)",
                false,
                "인터넷",
            ),
            ("The model SECRET does not exist", false, "다른 모델"),
            ("SECRET", false, "최신판"),
            ("", true, "codex login"),
        ] {
            let d = TempDir::new("codex-fail").unwrap();
            let l = json!({"type": "error", "message": m}).to_string();
            let e = fake_codex(&d, FEATURES, &l, 1)
                .run(&call(false))
                .unwrap_err();
            assert_eq!(matches!(e, BrainError::Blocked(_)), blocked, "{m}");
            assert!(
                e.to_string().contains(says) && !e.to_string().contains("SECRET"),
                "{e}"
            );
        }
    }

    #[test]
    fn gemini_blocks_every_tool_and_counts_all_models() {
        let d = TempDir::new("gemini-test").unwrap();
        let at = d.path().display().to_string();
        let out = json!({"response": "네.\n{\"a\": 2}", "stats": {"models": {
            "a": {"tokens": {"prompt": 5, "candidates": 1, "thoughts": 2, "cached": 0}},
            "b": {"tokens": {"prompt": 10, "candidates": 3, "thoughts": 0, "cached": 4}},
        }}});
        std::fs::write(d.path().join("out"), format!("알림 줄\n{out:#}")).unwrap();
        let p = d.path().join("gemini");
        script(
            &p,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{at}/args'\nls > '{at}/files'\ncat > '{at}/stdin'\ncat \"$GEMINI_SYSTEM_MD\" > '{at}/system'\n\
             while [ \"$1\" != --policy ]; do shift; done\ncat \"$2\" > '{at}/policy'\ncat '{at}/out'\n"
            ),
        );
        let mut g = Gemini::with(p.clone(), "flash", Duration::from_secs(10));
        let raw = g.run(&call(true)).unwrap();
        assert_eq!(raw.text, "{\"a\":2}");
        assert_eq!(
            (raw.usage.input, raw.usage.output, raw.usage.cache_read),
            (15, 6, 4)
        );
        assert!(read(&d, "policy").contains("deny"));
        assert!(read(&d, "args").contains("-m\nflash"));
        assert_eq!(read(&d, "files"), "", "작업 폴더는 비어 있다");
        assert!(
            read(&d, "system").contains("지시문") && read(&d, "system").contains("JSON 스키마")
        );
        assert_eq!(read(&d, "stdin"), "사용자 글");
        // 로그인하지 않음
        script(
            &p,
            "#!/bin/sh\necho '{\"error\":{\"message\":\"SECRET\",\"code\":41}}'\nexit 41\n",
        );
        let e = g.run(&call(false)).unwrap_err();
        assert!(
            matches!(&e, BrainError::Blocked(w) if w.contains("로그인")),
            "{e}"
        );
    }

    #[test]
    fn a_written_command_gets_the_text_without_a_shell() {
        let d = TempDir::new("custom-test").unwrap();
        let p = d.path().join("my ai");
        let at = d.path().display().to_string();
        script(
            &p,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{at}/args'\ncat > '{at}/stdin'\nprintf '\\033[32m답입니다\\033[0m\\n'\n"
            ),
        );
        let mut c = Custom::new("내 AI", &format!("'{}' --flag '$HOME;x'", p.display())).unwrap();
        let raw = c.run(&call(false)).unwrap();
        assert_eq!(raw.text, "답입니다", "터미널 색은 지운다");
        assert_eq!(read(&d, "args"), "--flag\n$HOME;x\n", "셸이 풀지 않는다");
        assert!(read(&d, "stdin").contains("지시문") && read(&d, "stdin").contains("사용자 글"));
        assert!(
            raw.usage.input > 0 && raw.usage.output > 0,
            "글자로 어림한다"
        );
        // {prompt} 자리
        let mut c = Custom::new("내 AI", &format!("'{}' -p {{prompt}}", p.display())).unwrap();
        c.run(&call(false)).unwrap();
        assert!(read(&d, "args").contains("사용자 글") && read(&d, "stdin").is_empty());
        // 실패
        script(&p, "#!/bin/sh\necho SECRET\nexit 3\n");
        let e = c.run(&call(false)).unwrap_err().to_string();
        assert!(e.contains("종료 값 3") && !e.contains("SECRET"), "{e}");
    }

    /// 끊을 때 CLI가 띄운 자식까지 끊는다
    #[test]
    fn a_slow_command_is_stopped_with_its_children() {
        let d = TempDir::new("slow-test").unwrap();
        let p = d.path().join("slow");
        let at = d.path().display();
        script(
            &p,
            format!("#!/bin/sh\nsleep 30 &\necho $! > '{at}/pid'\nwait\n"),
        );
        let mut c = Custom::new("느림", &p.display().to_string()).unwrap();
        c.timeout = Duration::from_millis(500);
        let t = Instant::now();
        assert_eq!(c.run(&call(false)).unwrap_err(), unavailable("시간 초과"));
        assert!(t.elapsed() < Duration::from_secs(5));
        let pid = read(&d, "pid");
        thread::sleep(Duration::from_millis(100));
        let alive = std::fs::read_to_string(format!("/proc/{}/stat", pid.trim()));
        assert!(
            alive.is_err() || alive.unwrap().contains(") Z"),
            "자식이 남았다"
        );
    }

    #[test]
    fn commands_split_like_words_and_refuse_shell_signs() {
        assert_eq!(
            words("ollama run 'qwen 3' \"a b\"").unwrap(),
            ["ollama", "run", "qwen 3", "a b"]
        );
        assert_eq!(words("x ''").unwrap(), ["x", ""]);
        assert!(words("  ").unwrap_err().contains("적어 주세요"));
        assert!(words("a 'b").unwrap_err().contains("따옴표"));
        assert!(words("cat a | b").unwrap_err().contains("셸 기호"));
        assert!(
            program_of("no-such-command-here")
                .unwrap_err()
                .contains("찾지 못했습니다")
        );
    }

    #[test]
    fn answers_are_trimmed_to_the_json() {
        assert_eq!(answer("<think>x</think> 글", false), "글");
        assert_eq!(
            answer("보세요 {여기} {\"a\":{\"b\":1}} 끝", true),
            "{\"a\":{\"b\":1}}"
        );
        assert_eq!(answer("JSON 없음", true), "JSON 없음");
        assert_eq!(answer("<think>끝없이", false), "");
        let u = guess("가나 abcd", "");
        assert_eq!((u.input, u.output), (4, 0));
    }
}
