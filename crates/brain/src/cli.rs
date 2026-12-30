//! Claude Code CLI 연결. 사용자가 이미 로그인해 둔 `claude` 명령을 자식 프로세스로 부른다.
//!
//! - 여백은 CLI의 인증 파일을 읽지 않는다. 인증은 CLI가 스스로 한다.
//! - 도구를 막는다: 검색할 때만 `WebSearch,WebFetch`, 아니면 도구 없음. 파일 쓰기·명령 실행 도구가 없으니 초안을 고칠 수 없다.
//! - MCP 서버는 붙이지 않는다(`--strict-mcp-config`), 세션을 남기지 않는다(`--no-session-persistence`).
//! - 사용자의 Claude Code 설정(hooks, CLAUDE.md, 권한)을 불러오지 않는다(`--setting-sources ""`). 로그인은 그대로.
//! - 작업 폴더는 빈 임시 폴더다. 어느 프로젝트의 지시 파일도 읽히지 않는다.
//! - 켜 둔 자료원은 검색 주소를 알려주어 WebFetch로 열게 하고, 끈 곳은 막는다([`crate::by_web`]).
//! - 본 주소는 도구 결과에 나온 주소와, 오류 없이 끝난 WebFetch의 주소다.
//! - CLI가 낸 오류 글은 옮기지 않는다. 종류 이름과 상태 번호로만 까닭을 가른다([`failure`]).
//! - 답을 받아도 CLI를 바로 끊지 않는다. 뒤에서 로그인을 갱신하거나 기록을 치우는 중일 수 있다([`let_finish`]).

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::by_web;
use crate::engine::{Backend, Call, Raw};
use crate::sources::{self, Registry};
use crate::tools::{self, State};
use crate::{BrainError, Usage};

pub const PROVIDER: &str = "claude-code";
const TIMEOUT: Duration = Duration::from_secs(300);
/// 답을 낸 CLI가 스스로 끝나기를 이만큼 기다린다(보통 0.2초면 끝난다)
const FINISH: Duration = Duration::from_secs(5);
/// CLI는 연결이 안 되거나 서버가 붐비면 열 번까지 3분쯤 스스로 다시 해 본다. 다섯 번째 실패(약 9초)에서 그만둔다
const MAX_RETRIES: u64 = 5;
/// 다음 시도까지 이보다 오래 쉰다고 하면 횟수를 채우지 않고 그만둔다(다섯 번째까지는 보통 10초를 넘지 않는다)
const MAX_RETRY_DELAY: Duration = Duration::from_secs(15);

pub struct Cli {
    program: PathBuf,
    model: String,
    timeout: Duration,
    sources: Arc<Registry>,
    /// 지난 부름에 든 양([`Backend::spent`])
    spent: Usage,
}

impl Cli {
    /// `model`이 "default"면 CLI가 정한 모델을 쓴다
    pub fn new(model: impl Into<String>) -> Self {
        Self::with(program(), model, TIMEOUT)
    }

    pub fn with(program: PathBuf, model: impl Into<String>, timeout: Duration) -> Self {
        Self {
            program,
            model: model.into(),
            timeout,
            sources: sources::shared(),
            spent: Usage::default(),
        }
    }

    /// `live`면 쓰는 대로 글 조각을 받는다
    fn args(&self, call: &Call, live: bool) -> Vec<String> {
        let mut a: Vec<String> = [
            "-p",
            "--output-format",
            "stream-json",
            "--verbose",
            "--strict-mcp-config",
            // 사용자의 Claude Code 설정(hooks, CLAUDE.md, 권한)을 불러오지 않는다.
            // hooks는 받은 글을 어디로든 보낼 수 있다. 로그인(OAuth)은 그대로 쓴다
            "--setting-sources",
            "",
            "--no-session-persistence",
            "--permission-mode",
            "dontAsk",
            "--tools",
            if call.search {
                "WebSearch,WebFetch"
            } else {
                ""
            },
        ]
        .map(String::from)
        .into();
        if live {
            a.push("--include-partial-messages".into());
        }
        // dontAsk는 미리 허락하지 않은 도구를 거절한다. 켠 도구만 허락한다
        if call.search {
            a.push("--allowedTools".into());
            a.push("WebSearch,WebFetch".into());
            let off: Vec<String> = by_web::blocked(&self.sources)
                .iter()
                .map(|h| format!("WebFetch(domain:{h})"))
                .collect();
            if !off.is_empty() {
                a.push("--disallowedTools".into());
                a.push(off.join(","));
            }
        }
        a.push("--system-prompt".into());
        a.push(if call.search {
            format!("{}{}", call.system, by_web::note(&self.sources))
        } else {
            call.system.clone()
        });
        if self.model != "default" && !self.model.is_empty() {
            a.push("--model".into());
            a.push(self.model.clone());
        }
        // CLI의 구조화 출력은 마지막 도구 호출이라 검색과 함께 써도 된다. 검색 도구가 답 끝에
        // 출처 목록을 붙이라고 시키므로, 검색할 때일수록 스키마가 있어야 JSON만 받는다
        if let Some((_, schema)) = &call.schema {
            a.push("--json-schema".into());
            a.push(schema.to_string());
        }
        a
    }
}

/// `YEOBAEK_CLAUDE`가 있으면 그것(시험·다른 설치 위치), 없으면 PATH와 흔한 설치 자리에서 찾은 `claude`.
/// Finder나 Dock에서 띄운 앱은 터미널의 PATH를 받지 못한다
pub(crate) fn program() -> PathBuf {
    if let Some(p) = std::env::var_os("YEOBAEK_CLAUDE") {
        return p.into();
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    find(
        NAME,
        std::env::split_paths(&path),
        dirs::home_dir().as_deref(),
    )
    .unwrap_or("claude".into())
}

/// 윈도에서 npm이 까는 `claude.cmd`는 찾지 않는다: 배치 파일에는 여러 줄 인자(지시문)를 넘길 수 없다
const NAME: &str = if cfg!(windows) {
    "claude.exe"
} else {
    "claude"
};

/// 명령을 PATH와 흔한 설치 자리에서 찾는다
pub(crate) fn find(
    name: &str,
    path: impl Iterator<Item = PathBuf>,
    home: Option<&Path>,
) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = path.collect();
    let in_home = [
        ".local/bin",
        ".claude/local",
        ".npm-global/bin",
        ".volta/bin",
        ".bun/bin",
        "AppData/Roaming/npm",
    ];
    dirs.extend(home.into_iter().flat_map(|h| in_home.map(|d| h.join(d))));
    dirs.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
    // nvm은 node 판마다 폴더가 따로다. 최근에 깐 것부터
    let mut nvm: Vec<_> = home
        .and_then(|h| std::fs::read_dir(h.join(".nvm/versions/node")).ok())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| (e.metadata().and_then(|m| m.modified()).ok(), e.path()))
        .collect();
    nvm.sort();
    dirs.extend(nvm.into_iter().rev().map(|(_, p)| p.join("bin")));
    dirs.into_iter()
        .filter(|d| d.is_absolute())
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

/// CLI를 부르는 명령. npm으로 깐 것은 옆에 있는 node가 필요하므로 그 폴더를 PATH 앞에 넣는다
pub(crate) fn command(program: &Path) -> Command {
    let mut c = Command::new(program);
    if let Some(dir) = program.parent().filter(|d| d.is_absolute()) {
        let old = std::env::var_os("PATH").unwrap_or_default();
        let all = std::iter::once(dir.to_path_buf()).chain(std::env::split_paths(&old));
        if let Ok(path) = std::env::join_paths(all) {
            c.env("PATH", path);
        }
    }
    // 창 앱이 부르면 검은 콘솔 창이 떴다 사라진다(CREATE_NO_WINDOW)
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000);
    c
}

/// 글에서 http(s) 주소를 뽑는다. 괄호나 한글이 든 주소(`…/wiki/배_(과일)`)는 어디까지인지 글마다 달라 두 꼴로 읽는다
fn urls(text: &str, out: &mut Vec<String>) {
    let re = regex::Regex::new(r#"https?://[^\s"'<>)\]}`]+"#).unwrap();
    for m in re.find_iter(text) {
        out.push(
            m.as_str()
                .trim_end_matches(['.', ',', ';', ':'])
                .to_string(),
        );
    }
    for r in yeobaek_core::doc::addresses(text) {
        if !out.iter().any(|u| *u == text[r.clone()]) {
            out.push(text[r].to_string());
        }
    }
}

/// Crossref의 답은 주소 없이 DOI만 준다. 논문 주소로 바꿔 본 주소에 넣는다
fn dois(text: &str, out: &mut Vec<String>) {
    let re = regex::Regex::new(r#"\b10\.\d{4,9}/[^\s"'<>\]}`*,]+"#).unwrap();
    for m in re.find_iter(text) {
        // `10.1016/S0140-6736(20)30183-5`처럼 괄호가 든 번호가 있다. 괄호 앞까지만인 글도 있어 둘 다 넣는다
        let whole = yeobaek_core::doc::trim_address(m.as_str());
        let short = whole.split(')').next().unwrap_or(whole);
        out.push(format!("https://doi.org/{whole}"));
        if short.len() < whole.len() && !short.contains('(') {
            out.push(format!("https://doi.org/{short}"));
        }
    }
}

/// WebFetch는 서버의 거절(429, 404)을 도구 오류가 아니라 글로 돌려준다
fn refused(text: &str) -> Option<String> {
    let code: String = text
        .trim_start()
        .strip_prefix("The server returned HTTP ")?
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    Some(format!("HTTP {code}"))
}

fn tool_text(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| p["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// stream-json 줄들을 읽는다
#[derive(Default)]
struct Reader {
    /// WebFetch 도구 호출 id → 주소
    fetches: Vec<(String, String)>,
    seen: Vec<String>,
    /// 연 주소와, 열지 못했으면 까닭
    opened: Vec<(String, Option<String>)>,
    /// 여기까지 든 양. 마지막 줄이 오면 그 줄의 값으로 바꾼다
    used: Usage,
    /// 세는 중인 답의 번호와 그 양(한 답이 여러 줄로 온다)
    message: (String, Usage),
    /// assistant 줄의 실패 종류 이름(`authentication_failed` 등)
    error: String,
    /// 쓰는 중인 글. 다시 해 보면(새 답이 시작하면) 처음부터다
    live: String,
    done: Option<Result<Raw, BrainError>>,
}

/// 이름으로만 쓸 글: 영문자, 숫자, `_`만 40자까지. 오류 글이 섞여 들어오지 않게
fn name_only(s: &str) -> String {
    s.chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .take(40)
        .collect()
}

/// 실패의 까닭. `subtype`은 실패해도 `success`라서 믿을 수 없다.
/// `result`는 마지막 줄, `name`은 assistant 줄에 있던 종류 이름
fn failure(result: &Value, name: &str) -> BrainError {
    let status = result["api_error_status"].as_u64();
    let blocked = |s: &str| BrainError::Blocked(s.into());
    let unavailable = |s: &str| BrainError::Unavailable(s.into());
    match (name, status) {
        ("authentication_failed", _) | (_, Some(401)) => blocked(
            "Claude Code 로그인이 풀렸습니다. 설정의 \u{201c}AI 연결\u{201d}에서 다시 로그인해 주세요",
        ),
        ("billing_error", _) => blocked(
            "Claude 계정의 잔액이나 결제에 문제가 있습니다. 터미널에서 claude를 열어 확인해 주세요",
        ),
        ("oauth_org_not_allowed", _) | (_, Some(403)) => blocked(
            "이 Claude 계정으로는 쓸 수 없습니다. 터미널에서 claude를 열어 어느 계정인지 봐 주세요",
        ),
        ("rate_limit", _) | (_, Some(429)) => blocked(
            "Claude 사용량 한도에 닿았습니다. 언제 풀리는지는 터미널의 claude에서 /usage로 볼 수 있습니다",
        ),
        ("model_not_found", _) => {
            unavailable("고른 모델을 쓸 수 없습니다. 설정에서 다른 모델을 골라 주세요")
        }
        _ if result["api_error"] == "connection_failed" => {
            unavailable("Claude에 연결하지 못했습니다. 인터넷 연결을 봐 주세요")
        }
        ("server_error" | "overloaded", _) | (_, Some(500..)) => {
            unavailable("Claude 서버가 붐빕니다. 잠시 뒤 다시 해 주세요")
        }
        _ => {
            let kind = match (name_only(name), result["subtype"].as_str()) {
                (n, _) if !n.is_empty() => n,
                (_, Some(s)) if s != "success" => name_only(s),
                _ => "까닭 모름".into(),
            };
            let status = status.map(|s| format!(" {s}")).unwrap_or_default();
            BrainError::Unavailable(format!("CLI 오류 {kind}{status}"))
        }
    }
}

/// 다시 해 보겠다는 줄(`api_retry`)을 보고 그만둘 까닭. 더 기다려 볼 만하면 `None`
fn give_up(retry: &Value) -> Option<BrainError> {
    let n = |k: &str| retry[k].as_u64().unwrap_or(0);
    let long = Duration::from_millis(n("retry_delay_ms")) > MAX_RETRY_DELAY;
    if n("attempt") < MAX_RETRIES && !long {
        return None;
    }
    let status = &retry["error_status"];
    // 사용량 한도라면 CLI가 다시 해 보지 않고 바로 끝낸다. 여기 오는 429는 잠깐 막힌 것이다
    if *status == 429 {
        return Some(BrainError::Unavailable(
            "Claude가 요청을 잠시 막았습니다. 잠시 뒤 다시 해 주세요".into(),
        ));
    }
    let name = retry["error"].as_str().unwrap_or("");
    // 서버에 닿지 못했으면 상태 번호가 없고 이름은 `unknown`이다
    let api_error = (status.is_null() && name == "unknown").then_some("connection_failed");
    Some(failure(
        &serde_json::json!({"api_error_status": status, "api_error": api_error}),
        name,
    ))
}

/// 답을 받은 뒤 CLI가 스스로 끝나기를 뒤에서 기다린다. 오래 걸리면 끝낸다.
/// `keep`(출력을 받는 쪽과 작업 폴더)은 그때까지 둔다: 먼저 버리면 CLI가 쓰다가 끊긴다
fn let_finish(mut child: Child, keep: impl Send + 'static) {
    thread::spawn(move || {
        let end = Instant::now() + FINISH;
        while Instant::now() < end && matches!(child.try_wait(), Ok(None)) {
            thread::sleep(Duration::from_millis(50));
        }
        let _ = child.kill();
        let _ = child.wait();
        drop(keep);
    });
}

/// `usage` 칸의 토큰. 웹 검색은 따로 센다([`Reader::total`])
fn tokens(u: &Value) -> Usage {
    let n = |k: &str| u[k].as_u64().unwrap_or(0);
    Usage {
        input: n("input_tokens") + n("cache_creation_input_tokens"),
        output: n("output_tokens"),
        cache_read: n("cache_read_input_tokens"),
        ..Default::default()
    }
}

impl Reader {
    /// 답 하나(assistant 줄)에 든 양과 WebSearch 부른 수를 더한다. 끝까지 못 받은 부름은 이것으로 센다
    /// (출력 토큰은 이 줄에 조금만 적혀 있어 실제보다 적다)
    fn count(&mut self, message: &Value) {
        let id = message["id"].as_str().unwrap_or("");
        let now = tokens(&message["usage"]);
        if id.is_empty() || self.message.0 != id {
            self.message = (id.into(), Usage::default());
        }
        let old = std::mem::replace(&mut self.message.1, now);
        self.used.input += now.input.saturating_sub(old.input);
        self.used.output += now.output.saturating_sub(old.output);
        self.used.cache_read += now.cache_read.saturating_sub(old.cache_read);
        let content = message["content"].as_array().into_iter().flatten();
        self.used.searches += content
            .filter(|c| c["type"] == "tool_use" && c["name"] == "WebSearch")
            .count() as u64;
    }

    /// 마지막 줄의 값. 실패한 줄에도 있다. WebSearch와 쪽 읽기는 CLI가 다른 모델에 따로 시켜서
    /// `usage`에는 없고 `modelUsage`에 모델마다 적힌다. 검색 수는 셋 가운데 큰 값을,
    /// 토큰은 모델을 모두 더한 것에서 두뇌의 몫을 뺀 나머지를 `helper`에 둔다
    fn total(&mut self, result: &Value) {
        let n = |x: &Value| x.as_u64().unwrap_or(0);
        let by_model = |k: &str| -> u64 {
            let models = result["modelUsage"].as_object().into_iter();
            models.flat_map(|m| m.values()).map(|m| n(&m[k])).sum()
        };
        let searches = n(&result["usage"]["server_tool_use"]["web_search_requests"])
            .max(by_model("webSearchRequests"))
            .max(self.used.searches);
        if result["usage"].is_object() {
            self.used = tokens(&result["usage"]);
        }
        self.used.searches = searches;
        let all = by_model("inputTokens")
            + by_model("cacheCreationInputTokens")
            + by_model("outputTokens");
        self.used.helper = all.saturating_sub(self.used.input + self.used.output);
    }

    fn line(&mut self, line: &str, structured: bool) {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return;
        };
        match v["type"].as_str() {
            Some("system") if v["subtype"] == "api_retry" => {
                self.done = give_up(&v).map(Err);
            }
            Some("stream_event") => {
                let e = &v["event"];
                if e["type"] == "message_start" {
                    self.live.clear();
                } else if let Some(t) = e["delta"]["text"].as_str() {
                    self.live.push_str(t);
                }
            }
            Some("assistant") => {
                if let Some(e) = v["error"].as_str() {
                    self.error = e.into();
                }
                self.count(&v["message"]);
                for c in v["message"]["content"].as_array().into_iter().flatten() {
                    if c["type"] == "tool_use"
                        && c["name"] == "WebFetch"
                        && let (Some(id), Some(url)) =
                            (c["id"].as_str(), c["input"]["url"].as_str())
                    {
                        self.fetches.push((id.into(), url.into()));
                    }
                }
            }
            Some("user") => {
                for c in v["message"]["content"].as_array().into_iter().flatten() {
                    if c["type"] != "tool_result" {
                        continue;
                    }
                    let id = c["tool_use_id"].as_str().unwrap_or("");
                    let url = self.fetches.iter().find(|(i, _)| i == id).map(|(_, u)| u);
                    let text = tool_text(&c["content"]);
                    let failed = if c["is_error"] == true {
                        Some("열지 못함".to_string())
                    } else {
                        url.and_then(|_| refused(&text))
                    };
                    if let Some(u) = url {
                        self.opened.push((u.clone(), failed.clone()));
                    }
                    if failed.is_some() {
                        continue;
                    }
                    if let Some(u) = url {
                        self.seen.push(u.clone());
                        if u.starts_with(crate::scholar::CROSSREF) {
                            dois(&text, &mut self.seen);
                        }
                    }
                    urls(&text, &mut self.seen);
                }
            }
            Some("result") => {
                self.total(&v);
                if v["is_error"] == true || v["subtype"] != "success" {
                    self.done = Some(Err(failure(&v, &self.error)));
                    return;
                }
                let text = if structured {
                    match &v["structured_output"] {
                        Value::Null => {
                            self.done = Some(Err(BrainError::Malformed(
                                "정해진 형식의 답이 없습니다".into(),
                            )));
                            return;
                        }
                        o => o.to_string(),
                    }
                } else {
                    v["result"].as_str().unwrap_or("").to_string()
                };
                let mut seen = std::mem::take(&mut self.seen);
                seen.sort();
                seen.dedup();
                self.done = Some(Ok(Raw {
                    text,
                    seen,
                    usage: self.used,
                    ..Default::default()
                }));
            }
            _ => {}
        }
    }
}

impl Backend for Cli {
    fn name(&self) -> &str {
        PROVIDER
    }

    fn model(&self) -> &str {
        &self.model
    }

    fn run(&mut self, call: &Call) -> Result<Raw, BrainError> {
        self.go(call, None)
    }

    fn stream(&mut self, call: &Call, on_text: &mut dyn FnMut(&str)) -> Result<Raw, BrainError> {
        self.go(call, Some(on_text))
    }

    fn spent(&mut self) -> Usage {
        std::mem::take(&mut self.spent)
    }
}

impl Cli {
    /// 한 번 부른다. `on_text`가 있으면 쓰는 대로 지금까지의 글을 알린다
    fn go(
        &mut self,
        call: &Call,
        mut on_text: Option<&mut dyn FnMut(&str)>,
    ) -> Result<Raw, BrainError> {
        let dir = TempDir::new("cli")
            .map_err(|_| BrainError::Unavailable("임시 폴더를 만들지 못했습니다".into()))?;
        let mut child = command(&self.program)
            .args(self.args(call, on_text.is_some()))
            .current_dir(dir.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| {
                BrainError::Unavailable(if e.kind() == std::io::ErrorKind::NotFound {
                    "claude 명령을 찾지 못했습니다. Claude Code를 설치하고 로그인해 주세요".into()
                } else {
                    "claude 명령을 실행하지 못했습니다".into()
                })
            })?;
        // 사용자 메시지는 인자가 아니라 표준 입력으로 넘긴다(프로세스 목록에 보이지 않게)
        if let Some(mut stdin) = child.stdin.take() {
            let user = call.user.clone();
            thread::spawn(move || {
                let _ = stdin.write_all(user.as_bytes());
            });
        }
        let stdout = child.stdout.take().expect("stdout");
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let deadline = Instant::now() + self.timeout;
        let mut reader = Reader::default();
        let structured = call.schema.is_some();
        let mut told = String::new();
        let out = loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match rx.recv_timeout(left) {
                Ok(line) => {
                    reader.line(&line, structured);
                    if let Some(tell) = on_text.as_mut()
                        && told != reader.live
                    {
                        told.clone_from(&reader.live);
                        tell(&told);
                    }
                    if let Some(done) = reader.done.take() {
                        break done;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    let _ = child.kill();
                    break Err(BrainError::Unavailable("시간 초과".into()));
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    break Err(BrainError::Unavailable(
                        "claude 명령이 답 없이 끝났습니다. 로그인했는지 봐 주세요".into(),
                    ));
                }
            }
        };
        self.spent = reader.used;
        // 답이 실패해도 자료원에 물은 것은 물은 것이다
        for (url, failed) in &reader.opened {
            if let Some(id) = by_web::searched(&self.sources, url) {
                self.sources
                    .record(&id, sources::Call::Search, failed.as_deref());
            }
        }
        let_finish(child, (rx, dir));
        out
    }
}

/// 빈 임시 폴더. 끝나면 지운다
pub(crate) struct TempDir(PathBuf);

impl TempDir {
    pub(crate) fn new(tag: &str) -> std::io::Result<Self> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let p = std::env::temp_dir().join(format!(
            "yeobaek-{tag}-{}-{nanos}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&p)?;
        Ok(Self(p))
    }

    pub(crate) fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// 깔려 있고 로그인했는지. CLI에게 묻는다(인증 파일은 읽지 않는다)
pub fn state() -> State {
    state_of(&program())
}

fn state_of(program: &Path) -> State {
    let status: Option<Value> = tools::ask(program, &["auth", "status"])
        .and_then(|(_, out)| serde_json::from_str(&out).ok());
    // 이메일 같은 다른 칸도 오지만 이것만 본다
    match status.and_then(|v| v["loggedIn"].as_bool()) {
        Some(true) => State::Ready,
        Some(false) => State::LoggedOut,
        // 이 명령이 없는 예전 판이면 로그인은 모른다
        None => match tools::ask(program, &["--version"]) {
            Some((0, _)) => State::Installed,
            _ => State::Missing,
        },
    }
}

/// 실행 파일을 만든다. 여기서 직접 쓰면 그 순간 다른 시험이 띄운 프로세스가 쓰기로 연 파일을 물려받아
/// "쓰는 중인 파일"(ETXTBSY)로 실행이 거절될 때가 있다. 쓰는 일을 자식에게 맡기면 여기서는 연 적이 없다
#[cfg(all(test, unix))]
pub(crate) fn script(p: &Path, text: impl AsRef<str>) {
    let mut sh = Command::new("sh")
        .args(["-c", "cat > \"$0\" && chmod 755 \"$0\""])
        .arg(p)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = sh.stdin.take().unwrap();
    stdin.write_all(text.as_ref().as_bytes()).unwrap();
    drop(stdin);
    assert!(sh.wait().unwrap().success());
}

#[cfg(all(test, unix))]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::engine::Engine;
    use crate::{AskRequest, Brain, CollectPacket};

    /// 받은 인자와 표준 입력을 파일에 적고, 정해 둔 줄들을 내는 가짜 claude
    fn fake(dir: &std::path::Path, lines: &[Value]) -> PathBuf {
        let out = dir.join("out.jsonl");
        std::fs::write(
            &out,
            lines
                .iter()
                .map(|l| l.to_string() + "\n")
                .collect::<String>(),
        )
        .unwrap();
        let p = dir.join("claude");
        script(
            &p,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{d}/args'\npwd > '{d}/cwd'\ncat > '{d}/stdin'\ncat '{o}'\n",
                d = dir.display(),
                o = out.display()
            ),
        );
        p
    }

    #[test]
    fn it_asks_claude_whether_it_is_logged_in() {
        let d = TempDir::new("cli-state").unwrap();
        let p = d.path().join("claude");
        let at = |body: &str| {
            script(&p, format!("#!/bin/sh\n{body}\n"));
            state_of(&p)
        };
        assert_eq!(
            at("echo '{\"loggedIn\": true, \"email\": \"x\"}'"),
            State::Ready
        );
        assert_eq!(at("echo '{\"loggedIn\": false}'; exit 1"), State::LoggedOut);
        assert_eq!(at("[ \"$1\" = --version ] || exit 1"), State::Installed);
        assert_eq!(state_of(&d.path().join("none")), State::Missing);
    }

    /// Finder에서 띄운 앱처럼 PATH에 없어도 흔한 자리에서 찾고, npm으로 깐 것이 옆의 node를 찾는다
    #[test]
    fn claude_is_found_outside_the_path() {
        let d = TempDir::new("find").unwrap();
        let home = d.path().join("home");
        let put = |dir: &str, name: &str, text: &str| {
            let dir = home.join(dir);
            std::fs::create_dir_all(&dir).unwrap();
            let p = dir.join(name);
            script(&p, text);
            p
        };
        let system = || std::iter::once(PathBuf::from("/없는 폴더"));
        let nvm = ".nvm/versions/node/v24.0.0/bin";
        let by_npm = put(nvm, "claude", "#!/usr/bin/env yeobaek-node\n");
        put(nvm, "yeobaek-node", "#!/bin/sh\necho 옆의 node\n");
        // 이 컴퓨터에 깔린 것이 있으면(/usr/local/bin) 그것이 먼저다
        let found = find(NAME, system(), Some(&home)).unwrap();
        assert!(found == by_npm || !found.starts_with(&home), "{found:?}");
        let out = command(&by_npm).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "옆의 node");

        let native = put(".local/bin", "claude", "#!/bin/sh\n");
        assert_eq!(find(NAME, system(), Some(&home)).unwrap(), native);
        // 터미널의 PATH에 있는 것이 먼저다
        let first = put("먼저", "claude", "#!/bin/sh\n");
        let path = std::iter::once(home.join("먼저"));
        assert_eq!(find(NAME, path, Some(&home)).unwrap(), first);
    }

    fn result(extra: Value) -> Value {
        let mut r = json!({"type": "result", "subtype": "success", "is_error": false,
            "usage": {"input_tokens": 5, "output_tokens": 3, "cache_read_input_tokens": 2,
                      "server_tool_use": {"web_search_requests": 1}}});
        for (k, v) in extra.as_object().unwrap() {
            r[k] = v.clone();
        }
        r
    }

    /// 같이 쓰기: 쓰는 대로 받는다. 끊겨서 다시 시작하면 처음부터 다시 보인다
    #[test]
    fn text_arrives_while_claude_writes() {
        let d = TempDir::new("cli-live").unwrap();
        let event = |e: Value| json!({"type": "stream_event", "event": e});
        let piece = |t: &str| {
            event(
                json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": t}}),
            )
        };
        let p = fake(
            d.path(),
            &[
                event(json!({"type": "message_start", "message": {}})),
                piece("끊긴 글"),
                event(json!({"type": "message_start", "message": {}})),
                event(
                    json!({"type": "content_block_delta", "index": 0, "delta": {"type": "thinking_delta", "thinking": "생각"}}),
                ),
                piece("담장 밑은"),
                piece(" 서늘했다."),
                result(json!({"result": "담장 밑은 서늘했다."})),
            ],
        );
        let call = |schema| Call {
            system: "쓴다".into(),
            user: "재료".into(),
            schema,
            search: false,
        };
        let mut live: Vec<String> = Vec::new();
        let mut cli = Cli::with(p, "default", Duration::from_secs(10));
        let raw = cli
            .stream(&call(None), &mut |t| live.push(t.into()))
            .unwrap();
        assert_eq!(raw.text, "담장 밑은 서늘했다.");
        assert_eq!(live, ["끊긴 글", "", "담장 밑은", "담장 밑은 서늘했다."]);
        let args = || std::fs::read_to_string(d.path().join("args")).unwrap();
        assert!(args().contains("--include-partial-messages"));
        cli.run(&call(None)).unwrap();
        assert!(!args().contains("--include-partial-messages"));
    }

    #[test]
    fn structured_call_has_no_tools_and_reads_structured_output() {
        let d = TempDir::new("test").unwrap();
        let items = json!({"items": [{"kind": "gap", "text": "반례가 빠졌다"}]});
        let p = fake(
            d.path(),
            &[
                json!({"type": "system", "subtype": "init"}),
                result(json!({"result": "무시", "structured_output": items})),
            ],
        );
        let mut b = Engine(Cli::with(p, "default", Duration::from_secs(10)));
        let r = b
            .ask(&AskRequest {
                purpose: "고래의 이동 경로".into(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(r.items.len(), 1);
        assert_eq!(
            (r.usage.input, r.usage.output, r.usage.cache_read),
            (5, 3, 2)
        );
        let args = std::fs::read_to_string(d.path().join("args")).unwrap();
        let args: Vec<&str> = args.lines().collect();
        let tools = args.iter().position(|a| *a == "--tools").unwrap();
        assert_eq!(args[tools + 1], "");
        assert!(!args.contains(&"--allowedTools"));
        for must in [
            "--strict-mcp-config",
            "--no-session-persistence",
            "--json-schema",
        ] {
            assert!(args.contains(&must), "{must}");
        }
        // 사용자의 Claude Code 설정(hooks 등)은 불러오지 않는다
        let sources = args.iter().position(|a| *a == "--setting-sources").unwrap();
        assert_eq!(args[sources + 1], "");
        assert!(!args.contains(&"--model"));
        // 사용자 메시지는 인자에 없고 표준 입력으로 갔다
        assert!(!args.iter().any(|a| a.contains("고래의 이동")));
        assert!(
            std::fs::read_to_string(d.path().join("stdin"))
                .unwrap()
                .contains("고래의 이동")
        );
        // 작업 폴더는 빈 임시 폴더
        let cwd = std::fs::read_to_string(d.path().join("cwd")).unwrap();
        assert!(!cwd.trim().starts_with(&*d.path().to_string_lossy()));
    }

    #[test]
    fn addresses_with_brackets_and_korean_are_seen_whole() {
        let mut seen = Vec::new();
        urls(
            r#"[{"url":"https://ko.wikipedia.org/wiki/배_(과일)"}] [둘](https://a.kr/x) https://a.kr/배,"#,
            &mut seen,
        );
        dois(
            "DOI: 10.1016/S0140-6736(20)30183-5. (10.5555/x)도",
            &mut seen,
        );
        for want in [
            "https://ko.wikipedia.org/wiki/배_(과일)",
            "https://a.kr/x",
            "https://a.kr/배",
            "https://doi.org/10.1016/S0140-6736(20)30183-5",
            "https://doi.org/10.5555/x",
        ] {
            assert!(seen.iter().any(|u| u == want), "{want}: {seen:?}");
        }
    }

    #[test]
    fn search_allows_only_web_tools_and_collects_seen() {
        let d = TempDir::new("test").unwrap();
        let p = fake(
            d.path(),
            &[
                json!({"type": "assistant", "message": {"content": [
                    {"type": "tool_use", "id": "t1", "name": "WebSearch", "input": {"query": "q"}},
                    {"type": "tool_use", "id": "t2", "name": "WebFetch", "input": {"url": "https://fetched.example/a"}},
                    {"type": "tool_use", "id": "t3", "name": "WebFetch", "input": {"url": "https://failed.example/b"}},
                ]}}),
                json!({"type": "user", "message": {"content": [
                    {"type": "tool_result", "tool_use_id": "t1", "content": [{"type": "text", "text": "Links: [{\"url\":\"https://found.example/x\"}]."}]},
                    {"type": "tool_result", "tool_use_id": "t2", "content": "본문"},
                    {"type": "tool_result", "tool_use_id": "t3", "content": "https://inside-error.example", "is_error": true},
                ]}}),
                result(
                    json!({"result": "글\n\nSources: ...", "structured_output": {"cards": [], "next": []}}),
                ),
            ],
        );
        let mut b = Engine(Cli::with(p, "sonnet", Duration::from_secs(10)));
        let c = b.collect(&CollectPacket::default()).unwrap();
        assert_eq!(
            c.seen,
            vec!["https://fetched.example/a", "https://found.example/x"]
        );
        assert_eq!(c.usage.searches, 1);
        let args = std::fs::read_to_string(d.path().join("args")).unwrap();
        let args: Vec<&str> = args.lines().collect();
        let tools = args.iter().position(|a| *a == "--tools").unwrap();
        assert_eq!(args[tools + 1], "WebSearch,WebFetch");
        let allowed = args.iter().position(|a| *a == "--allowedTools").unwrap();
        assert_eq!(args[allowed + 1], "WebSearch,WebFetch");
        assert!(args.contains(&"--json-schema"));
        let m = args.iter().position(|a| *a == "--model").unwrap();
        assert_eq!(args[m + 1], "sonnet");
    }

    /// 켜 둔 자료원은 주소를 알려주고, 끈 곳은 막고, 찾은 것은 장부에 센다
    #[test]
    fn sources_are_searched_with_the_web_tools() {
        use crate::sources::{ARXIV, CROSSREF, SourceConfig, WIKIPEDIA};
        let d = TempDir::new("test").unwrap();
        let open = |id: &str, url: &str| json!({"type": "tool_use", "id": id, "name": "WebFetch", "input": {"url": url}});
        let got = |id: &str, text: &str| json!({"type": "tool_result", "tool_use_id": id, "content": text});
        let wiki = "https://ko.wikipedia.org/w/api.php?gsrsearch=a";
        let p = fake(
            d.path(),
            &[
                json!({"type": "assistant", "message": {"content": [
                    open("t1", "https://api.crossref.org/works?query.bibliographic=a"),
                    open("t2", wiki),
                    open("t3", "https://ko.wikipedia.org/wiki/%EA%B0%80"),
                ]}}),
                json!({"type": "user", "message": {"content": [
                    got("t1", "- **DOI:** 10.1162/tacl_a_00638, 2024. 다음 10.5555/x."),
                    got("t2", "The server returned HTTP 429 Too Many Requests.\nRetry-After: 1"),
                    got("t3", "10.9999/not-crossref"),
                ]}}),
                result(json!({"structured_output": {"cards": [], "next": []}})),
            ],
        );
        let mut cli = Cli::with(p, "default", Duration::from_secs(10));
        cli.sources = Arc::default();
        cli.sources.configure(
            [(
                ARXIV.to_string(),
                SourceConfig {
                    on: false,
                    ..Default::default()
                },
            )]
            .into(),
        );
        let sources = cli.sources.clone();
        let mut b = Engine(cli);
        let c = b.collect(&CollectPacket::default()).unwrap();
        assert!(
            c.seen
                .contains(&"https://doi.org/10.1162/tacl_a_00638".into())
        );
        assert!(c.seen.contains(&"https://doi.org/10.5555/x".into()));
        assert!(
            !c.seen.iter().any(|u| u == wiki || u.contains("9999")),
            "{:?}",
            c.seen
        );
        let count = |id: &str| sources.today(id).unwrap();
        assert_eq!(
            (count(CROSSREF).searches, count(WIKIPEDIA).searches),
            (1, 1)
        );
        assert_eq!(count(WIKIPEDIA).last.unwrap().error.unwrap(), "HTTP 429");
        let args = std::fs::read_to_string(d.path().join("args")).unwrap();
        assert!(
            args.contains("https://api.crossref.org/works?") && !args.contains("arxiv.org/api")
        );
        assert!(args.contains("--disallowedTools\nWebFetch(domain:arxiv.org),"));

        // 찾지 않는 부름에는 자료원이 없다
        b.ask(&AskRequest::default()).ok();
        let args = std::fs::read_to_string(d.path().join("args")).unwrap();
        assert!(!args.contains("crossref") && !args.contains("--disallowedTools"));
    }

    #[test]
    fn errors_missing_program_and_timeout() {
        let d = TempDir::new("test").unwrap();
        let p = fake(
            d.path(),
            &[
                json!({"type": "result", "subtype": "error_during_execution",
            "is_error": true, "result": "secret detail"}),
            ],
        );
        let call = Call {
            system: "s".into(),
            user: "u".into(),
            schema: None,
            search: false,
        };
        let e = Cli::with(p, "default", Duration::from_secs(10))
            .run(&call)
            .unwrap_err();
        assert_eq!(
            e,
            BrainError::Unavailable("CLI 오류 error_during_execution".into())
        );

        let missing =
            Cli::with(d.path().join("nope"), "default", Duration::from_secs(1)).run(&call);
        assert!(matches!(missing, Err(BrainError::Unavailable(m)) if m.contains("찾지 못했")));

        let slow = d.path().join("slow");
        script(&slow, "#!/bin/sh\ncat > /dev/null\nsleep 5\n");
        let t = Instant::now();
        let e = Cli::with(slow, "default", Duration::from_millis(300))
            .run(&call)
            .unwrap_err();
        assert_eq!(e, BrainError::Unavailable("시간 초과".into()));
        assert!(t.elapsed() < Duration::from_secs(3));
    }

    /// WebSearch는 다른 모델이 따로 찾아서 `usage`에는 0으로, `modelUsage`에 모델마다 적힌다(진짜 CLI에서 본 꼴)
    #[test]
    fn work_done_by_another_model_is_counted() {
        let mut r = Reader::default();
        r.line(
            &json!({"type": "result", "subtype": "success", "is_error": false, "result": "글",
                "usage": {"input_tokens": 6, "cache_creation_input_tokens": 4, "output_tokens": 3,
                          "server_tool_use": {"web_search_requests": 0}},
                "modelUsage": {"main": {"inputTokens": 6, "cacheCreationInputTokens": 4, "outputTokens": 3, "webSearchRequests": 0},
                               "helper": {"inputTokens": 9000, "outputTokens": 200, "cacheReadInputTokens": 50, "webSearchRequests": 2},
                               "other": {"webSearchRequests": 1}}})
            .to_string(),
            false,
        );
        let raw = r.done.unwrap().unwrap();
        assert_eq!(
            raw.usage,
            Usage {
                input: 10,
                output: 3,
                cache_read: 0,
                searches: 3,
                helper: 9200
            }
        );
    }

    /// 답을 못 받아도 쓴 양은 남는다: 형식이 틀린 답, 실패한 답, 시간 초과
    #[test]
    fn failed_calls_still_say_what_they_used() {
        let say = |id: &str, out: u64, content: Value| {
            json!({"type": "assistant", "message": {"id": id, "content": content,
                "usage": {"input_tokens": 2, "cache_creation_input_tokens": 100, "cache_read_input_tokens": 30, "output_tokens": out}}})
        };
        let search = json!([{"type": "tool_use", "id": "t1", "name": "WebSearch", "input": {}}]);
        let lines = [
            // 한 답이 두 줄로 온다. 양은 한 번만 센다
            say("m1", 5, json!([{"type": "text", "text": "찾는다"}])),
            say("m1", 5, search),
            say("m2", 7, json!([])),
        ];
        let used = |input, output, cache_read, searches| Usage {
            input,
            output,
            cache_read,
            searches,
            helper: 0,
        };
        let packet = CollectPacket::default();

        // 형식이 틀린 답과 실패한 답: 마지막 줄의 값
        for last in [
            result(json!({"structured_output": null})),
            result(json!({"is_error": true, "api_error_status": 529})),
            result(json!({"structured_output": {"cards": "아님"}})),
        ] {
            let d = TempDir::new("test").unwrap();
            let mut all = lines.to_vec();
            all.push(last);
            let mut b = Engine(Cli::with(
                fake(d.path(), &all),
                "default",
                Duration::from_secs(10),
            ));
            assert!(b.collect(&packet).is_err());
            assert_eq!(b.spent(), used(5, 3, 2, 1));
            assert_eq!(b.spent(), Usage::default(), "한 번만 꺼낸다");
        }

        // 답 없이 끝났다: 그때까지 온 줄을 더한 값
        let d = TempDir::new("test").unwrap();
        let p = fake(d.path(), &lines);
        let mut b = Engine(Cli::with(p, "default", Duration::from_secs(10)));
        assert!(b.collect(&packet).is_err());
        assert_eq!(b.spent(), used(204, 12, 60, 1));
    }

    /// 진짜 Claude Code 2.1.358이 실패할 때 낸 줄의 꼴이다. 여섯 가지 모두 `subtype`은 `success`다
    #[test]
    fn failures_say_why_without_the_cli_text() {
        let call = Call {
            system: "s".into(),
            user: "u".into(),
            schema: None,
            search: false,
        };
        for (error, status, api_error, blocked, says) in [
            (
                json!("rate_limit"),
                json!(429),
                json!("usage_limit_reached"),
                true,
                "사용량 한도",
            ),
            (
                json!("authentication_failed"),
                json!(401),
                Value::Null,
                true,
                "로그인이 풀렸",
            ),
            (
                json!("billing_error"),
                json!(400),
                Value::Null,
                true,
                "잔액",
            ),
            (
                json!("model_not_found"),
                json!(404),
                Value::Null,
                false,
                "고른 모델",
            ),
            (
                json!("server_error"),
                json!(529),
                Value::Null,
                false,
                "붐빕니다",
            ),
            (
                json!("server_error"),
                Value::Null,
                json!("connection_failed"),
                false,
                "인터넷",
            ),
            (
                json!("invalid_request"),
                json!(400),
                Value::Null,
                false,
                "invalid_request 400",
            ),
            (Value::Null, Value::Null, Value::Null, false, "까닭 모름"),
        ] {
            let d = TempDir::new("test").unwrap();
            let p = fake(
                d.path(),
                &[
                    json!({"type": "assistant", "error": error, "message": {"content": [
                        {"type": "text", "text": "secret detail"}]}}),
                    json!({"type": "result", "subtype": "success", "is_error": true, "result": "secret detail",
                        "api_error_status": status, "api_error": api_error}),
                ],
            );
            let e = Cli::with(p, "default", Duration::from_secs(10))
                .run(&call)
                .unwrap_err();
            assert_eq!(matches!(e, BrainError::Blocked(_)), blocked, "{e:?}");
            let e = e.to_string();
            assert!(e.contains(says), "{e}");
            assert!(!e.contains("success") && !e.contains("secret"), "{e}");
        }
    }

    /// 진짜 Claude Code 2.1.358이 다시 해 보며 낸 줄의 꼴
    fn retry(attempt: u64, delay: u64, status: Value, error: &str) -> Value {
        json!({"type": "system", "subtype": "api_retry", "attempt": attempt, "max_retries": 10,
            "retry_delay_ms": delay, "error_status": status, "error": error})
    }

    /// 다섯 번째 실패에서 까닭을 말하고 그만둔다. CLI가 끝나기를 기다리지 않는다
    #[test]
    fn retries_end_early_and_say_why() {
        let call = Call {
            system: "s".into(),
            user: "u".into(),
            schema: None,
            search: false,
        };
        for (status, error, says) in [
            (Value::Null, "unknown", "인터넷"),
            (json!(529), "overloaded", "붐빕니다"),
            (json!(500), "server_error", "붐빕니다"),
            (json!(429), "rate_limit", "잠시 막았"),
        ] {
            let d = TempDir::new("test").unwrap();
            let lines: Vec<Value> = (1..=5)
                .map(|n| retry(n, 600 * n, status.clone(), error))
                .collect();
            let p = fake(d.path(), &lines);
            let more = std::fs::read_to_string(&p).unwrap() + "sleep 4\n";
            script(&p, more);
            let t = Instant::now();
            let e = Cli::with(p, "default", Duration::from_secs(10))
                .run(&call)
                .unwrap_err();
            assert!(t.elapsed() < Duration::from_secs(3), "{error}");
            // 잠깐의 일이라 저절로 하는 일을 멈추지 않는다
            assert!(matches!(e, BrainError::Unavailable(_)), "{e:?}");
            assert!(e.to_string().contains(says), "{e}");
        }
    }

    /// 몇 번 만에 풀리면 답을 받는다. 풀린 뒤 다시 막히면 처음부터 센다
    #[test]
    fn a_short_trouble_is_waited_out() {
        let mut r = Reader::default();
        for n in [1, 2, 3, 4, 1, 2, 3, 4] {
            r.line(&retry(n, 9_999, Value::Null, "unknown").to_string(), false);
            assert!(r.done.is_none(), "{n}");
        }
        r.line(&result(json!({"result": "답"})).to_string(), false);
        assert_eq!(r.done.take().unwrap().unwrap().text, "답");
        // 한참 뒤에 다시 하겠다면 바로 그만둔다
        r.line(
            &retry(1, 60_000, json!(529), "overloaded").to_string(),
            false,
        );
        assert!(r.done.unwrap().is_err());
    }

    /// 진짜 CLI를 닫힌 문에 붙여 본다. 로그인은 필요 없고 밖으로 나가지 않는다:
    /// `cargo test -p yeobaek-brain real_cli_offline -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_cli_offline() {
        let d = TempDir::new("offline").unwrap();
        let p = d.path().join("claude");
        script(
            &p,
            format!(
                "#!/bin/sh\nexport CLAUDE_CONFIG_DIR='{}' ANTHROPIC_API_KEY=dummy \
                 ANTHROPIC_BASE_URL=http://127.0.0.1:9 NO_PROXY=127.0.0.1\nexec '{}' \"$@\"\n",
                d.path().display(),
                program().display()
            ),
        );
        let t = Instant::now();
        let e = Cli::with(p, "default", TIMEOUT)
            .run(&Call {
                system: "s".into(),
                user: "u".into(),
                schema: None,
                search: false,
            })
            .unwrap_err();
        println!("{:?} {e}", t.elapsed());
        assert!(e.to_string().contains("인터넷"), "{e}");
        assert!(t.elapsed() < Duration::from_secs(20));
    }

    /// 답은 바로 돌려주고, CLI가 그 뒤에 하던 일(로그인 갱신 등)은 끝나게 둔다
    #[test]
    fn the_cli_may_finish_after_answering() {
        let d = TempDir::new("test").unwrap();
        let p = d.path().join("claude");
        let saved = d.path().join("saved");
        script(
            &p,
            format!(
                "#!/bin/sh\ncat > /dev/null\necho '{}'\nsleep 1\necho more && ls . && echo ok > '{}'\n",
                result(json!({"result": "답"})),
                saved.display()
            ),
        );
        let t = Instant::now();
        let raw = Cli::with(p, "default", Duration::from_secs(10))
            .run(&Call {
                system: "s".into(),
                user: "u".into(),
                schema: None,
                search: false,
            })
            .unwrap();
        assert_eq!(raw.text, "답");
        assert!(
            t.elapsed() < Duration::from_millis(900),
            "답을 붙들지 않는다"
        );
        while !saved.exists() && t.elapsed() < Duration::from_secs(4) {
            thread::sleep(Duration::from_millis(50));
        }
        assert!(saved.exists(), "뒤에 하던 일이 끊겼다");
    }

    /// 진짜 `claude` 명령으로 한 바퀴. 로그인한 CLI가 있어야 하므로 평소에는 돌지 않는다:
    /// `cargo test -p yeobaek-brain real_cli -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_cli_round_trip() {
        use crate::ReviewRequest;
        use crate::block::{BlockKind, BlockRequest, Evidence};
        let model = std::env::var("YEOBAEK_CLI_MODEL").unwrap_or_else(|_| "haiku".into());
        let mut b = Engine(Cli::new(model));
        let purpose = "도시 숲이 여름 기온을 낮추는지 따져 보는 글".to_string();
        let r = b
            .ask(&AskRequest {
                purpose: purpose.clone(),
                ..Default::default()
            })
            .unwrap();
        println!("ask {:?}", r.items);
        let r = b
            .review(&ReviewRequest {
                purpose: purpose.clone(),
                claims: vec!["나무를 심으면 도시는 반드시 시원해진다.".into()],
                ..Default::default()
            })
            .unwrap();
        println!("review {:?}", r.critiques);
        let r = b
            .block(&BlockRequest {
                kind: BlockKind::Table,
                instruction: "세 도시의 기온 차를 표로".into(),
                purpose: purpose.clone(),
                evidence: vec![Evidence {
                    title: "조사".into(),
                    locator: "본문".into(),
                    text: "가 도시는 2.1도, 나 도시는 1.4도, 다 도시는 0.8도 낮았다.".into(),
                }],
                ..Default::default()
            })
            .unwrap();
        println!("block {:?}", r.draft);
        let packet = CollectPacket {
            purpose,
            recent: vec!["가로수 그늘이 보행자 체감 온도를 낮춘다는 연구가 있다.".into()],
            search_terms: vec!["urban tree canopy cooling".into()],
            ..Default::default()
        };
        for _ in 0..3 {
            let raw = b.0.run(&Call {
                system: crate::wire::COLLECT_SYSTEM.into(),
                user: crate::wire::collect_message(&packet),
                schema: None,
                search: true,
            });
            println!("raw collect {raw:?}");
        }
        let c = b.collect(&packet).unwrap();
        println!("collect {} cards, seen {:?}", c.cards.len(), c.seen);
    }

    /// 진짜 CLI로 글만 읽기. 구절이 본문에 있는지, 되풀이가 사용자 문장이 되는지 본다.
    /// `cargo test -p yeobaek-brain real_cli_reading -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_cli_reading() {
        use crate::reading::{ReadRequest, check, find_quote};
        let model = std::env::var("YEOBAEK_CLI_MODEL").unwrap_or_else(|_| "haiku".into());
        let mut b = Engine(Cli::new(model));
        let draft = "도시의 여름 기온은 해마다 오르고, 그늘 없는 길을 걷는 사람이 가장 먼저 더위를 겪는다. \
            이 글은 가로수를 늘리는 것이 에어컨을 늘리는 것보다 보행자에게 더 큰 도움이 된다고 본다.\n\n\
            서울의 한 조사에서 가로수 그늘 아래 보도의 표면 온도는 햇볕 아래보다 15도 낮았다. \
            체감 온도도 3도가량 낮았다. 에어컨은 실내를 식히지만 실외기의 열을 길로 내보낸다.\n\n\
            따라서 구청은 냉방 쉼터를 늘리기 전에 보도마다 가로수를 심을 자리를 먼저 찾아야 한다.";
        let req = ReadRequest {
            draft: draft.into(),
        };
        let made = b.read(&req).unwrap();
        println!("raw {:#?}", made.draft);
        let r = check(draft, made, &yeobaek_core::guard::GuardConfig::default());
        println!("checked {r:#?}");
        assert!(!r.claims.is_empty(), "주장을 하나도 남기지 못했다");
        for c in &r.claims {
            assert!(find_quote(draft, &c.quote).is_some());
        }
    }

    /// 진짜 CLI가 켜 둔 자료원을 찾고, 찾은 것이 출처 확인까지 지나는지 본다.
    /// `cargo test -p yeobaek-brain real_cli_sources -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_cli_sources() {
        let model = std::env::var("YEOBAEK_CLI_MODEL").unwrap_or_else(|_| "haiku".into());
        let run = |genre: &str, text: &str| {
            let p = CollectPacket {
                purpose: format!("## 글 종류\n\n{genre}\n"),
                recent: vec![text.into()],
                focus: vec![text.into()],
                ..Default::default()
            };
            let t = Instant::now();
            let check = crate::scholar::Checker::standard(false).unwrap();
            let g = crate::collect(
                &mut Engine(Cli::new(model.clone())),
                &p,
                text,
                &Default::default(),
                &check,
            );
            (g.unwrap(), t.elapsed())
        };
        let cases = [
            (
                "논문",
                "언어 모델은 긴 입력의 가운데에 놓인 정보를 잘 쓰지 못한다.",
            ),
            (
                "블로그",
                "한국의 합계출산율은 해마다 내려가 세계에서 가장 낮은 축에 든다.",
            ),
            (
                "수필",
                "청계천을 걸으면 이 물길이 한때 덮여 있었다는 것이 믿기지 않는다.",
            ),
        ];
        std::thread::scope(|s| {
            let runs = cases.map(|(g, t)| (g, s.spawn(move || run(g, t))));
            for (genre, r) in runs {
                let (g, took) = r.join().unwrap();
                println!("== {genre} {}초 {:?}", took.as_secs(), g.usage);
                for c in &g.kept {
                    println!("남음 {:?} {}: {}", c.kind, c.about, c.summary);
                    for s in &c.sources {
                        println!("   {} | {} | {}", s.title, s.url, s.quote);
                    }
                }
                for (c, why) in &g.dropped {
                    println!("버림 {}: {why:?} {:?}", c.about, c.sources);
                }
            }
        });
        let sources = sources::shared();
        for i in sources::BUILTIN {
            println!("{}: {:?}", i.name, sources.today(i.id).unwrap());
        }
    }

    /// 진짜 CLI로 같은 문단의 자료를 글 종류만 바꿔 모은다. 소설이면 근거와 반론을 찾지 않아야 한다.
    /// `cargo test -p yeobaek-brain real_cli_genres -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_cli_genres() {
        use yeobaek_core::card::CardKind;
        let model = std::env::var("YEOBAEK_CLI_MODEL").unwrap_or_else(|_| "haiku".into());
        let collect = |genre: &str| {
            let text = "1970년대 청계천 봉제 공장의 다락방은 허리를 펼 수 없을 만큼 낮았다. \
                미싱을 돌리는 아이들은 하루 열네 시간을 일했고, 창문이 없어 먼지가 가라앉지 않았다.";
            let p = CollectPacket {
                purpose: format!("## 글 종류\n\n{genre}\n"),
                recent: vec![text.into()],
                focus: vec![text.into()],
                search_terms: vec!["청계천".into(), "봉제 공장".into(), "다락방".into()],
                ..Default::default()
            };
            Engine(Cli::new(model.clone())).collect(&p).unwrap().cards
        };
        let all: Vec<_> = std::thread::scope(|t| {
            let runs = ["논문", "블로그", "소설"].map(|g| (g, t.spawn(move || collect(g))));
            runs.map(|(g, r)| (g, r.join().unwrap())).into()
        });
        for (genre, cards) in &all {
            println!("== {genre}");
            for c in cards {
                let urls: Vec<_> = c.sources.iter().map(|s| &s.url).collect();
                println!("{:?} {} {urls:?}\n   {}", c.kind, c.about, c.summary);
            }
        }
        let story = &all[2].1;
        assert!(!story.is_empty());
        assert!(
            story
                .iter()
                .all(|c| matches!(c.kind, CardKind::Related | CardKind::Definition))
        );
    }

    /// 진짜 CLI로 자료원 관리. `cargo test -p yeobaek-brain real_cli_manage -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_cli_manage() {
        use crate::manage::{Action, ManageRequest, manage, tests::known};
        let model = std::env::var("YEOBAEK_CLI_MODEL").unwrap_or_else(|_| "haiku".into());
        let mut b = Engine(Cli::new(model));
        let mut ask = |words: &str| {
            let p = manage(&mut b, &ManageRequest::new(words, known()).unwrap()).unwrap();
            println!(
                "{words}\n  {:?}\n  버림 {:?}\n  {}",
                p.changes, p.dropped, p.note
            );
            p
        };
        let acts = |p: &crate::manage::Plan| -> Vec<(Action, String, u32)> {
            p.changes
                .iter()
                .map(|c| (c.action, c.id.clone(), c.value))
                .collect()
        };
        let p = ask("논문은 당분간 필요 없고, 나무 소식은 아침마다 한 번씩 새 글 가져와 줘");
        assert_eq!(
            acts(&p),
            [
                (Action::Off, "arxiv".into(), 0),
                (Action::Every, "my-1".into(), 24)
            ]
        );
        let p = ask("https://blog.example/rss 이것도 '도시숲'이라는 이름으로 넣어줘");
        assert_eq!(p.changes[0].url, "https://blog.example/rss");
        let p = ask("한겨레 신문도 등록해 줘");
        assert!(p.changes.is_empty() && !p.note.is_empty());
    }

    /// 진짜 CLI로 쓸거리 추천. `cargo test -p yeobaek-brain real_cli_suggest -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_cli_suggest() {
        use crate::suggest::{MaterialKind, suggest, tests::request};
        let model = std::env::var("YEOBAEK_CLI_MODEL").unwrap_or_else(|_| "haiku".into());
        let mut b = Engine(Cli::new(model));
        let mut req = request();
        for turn in 1..=2 {
            let s = suggest(&mut b, &req, &Default::default()).unwrap();
            println!("{turn}: {:#?}\n버림 {:?}", s.items, s.dropped);
            assert!(s.items.iter().any(|i| !i.text.is_empty()));
            if turn == 1 {
                assert!(
                    s.items
                        .iter()
                        .flat_map(|i| &i.basis)
                        .any(|m| m.kind == MaterialKind::Card),
                    "모아 두고 쓰지 않은 자료를 짚지 못했다"
                );
            }
            req.already.extend(s.items.into_iter().map(|i| i.what));
        }
    }
}
