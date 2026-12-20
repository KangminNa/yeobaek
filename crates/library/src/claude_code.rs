//! Claude Code 지난 대화 읽기. 이 컴퓨터에 남은 대화 기록 파일(`~/.claude/projects/<프로젝트>/<세션>.jsonl`)을 읽기만 한다.
//!
//! 남기는 것은 사람이 한 말과 모델이 한 말의 글뿐이다. 누가 한 말인지 나눈다(모델의 제안이 사용자의 생각처럼 섞이지 않게).
//! 버리는 것: 도구 호출과 결과(파일 내용, 명령 출력), 모델의 생각, 앱이 끼워 넣은 글(`isMeta`, 슬래시 명령 표시,
//! `<system-reminder>`), 압축 요약, 하위 에이전트 대화(`isSidechain`). 형식을 모르는 줄은 건너뛴다(파일 형식은 바뀔 수 있다).
//! 인증 파일(`~/.claude/.credentials.json` 등)은 열지 않는다.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;
use serde_json::Value;

/// 가져온 대화의 출처 이름(색인 `turns.source`)
pub const SOURCE: &str = "claude-code";

/// 찾은 대화 파일 하나
#[derive(Debug, Clone, Serialize)]
pub struct Found {
    pub path: PathBuf,
    pub session_id: String,
    /// 작업 폴더 이름(마지막 부분). 모르면 기록 폴더 이름
    pub project: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Speaker {
    User,
    Model,
}

impl Speaker {
    pub fn as_str(self) -> &'static str {
        match self {
            Speaker::User => "user",
            Speaker::Model => "model",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Turn {
    /// 원래 기록의 줄 id. 다시 가져와도 같은 말을 두 번 넣지 않는다
    pub uid: String,
    pub at_ms: u64,
    pub speaker: Speaker,
    pub text: String,
}

/// 기록 폴더: `CLAUDE_CONFIG_DIR`이 있으면 그 아래, 없으면 `~/.claude/projects`
pub fn default_dir() -> Option<PathBuf> {
    match std::env::var_os("CLAUDE_CONFIG_DIR").filter(|v| !v.is_empty()) {
        Some(d) => Some(PathBuf::from(d).join("projects")),
        None => dirs::home_dir().map(|h| h.join(".claude").join("projects")),
    }
}

/// 프로젝트 폴더마다 바로 아래 `.jsonl`(하위 에이전트 폴더는 보지 않는다). 없으면 빈 목록
pub fn scan(dir: &Path) -> Vec<Found> {
    let mut out = Vec::new();
    let Ok(projects) = fs::read_dir(dir) else {
        return out;
    };
    for p in projects.flatten() {
        let pdir = p.path();
        if !pdir.is_dir() {
            continue;
        }
        let Ok(files) = fs::read_dir(&pdir) else {
            continue;
        };
        for f in files.flatten() {
            let path = f.path();
            if path.extension().and_then(|e| e.to_str()) != Some("jsonl") || !path.is_file() {
                continue;
            }
            let session_id = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let project = project_of(&path).unwrap_or_else(|| {
                p.file_name()
                    .to_string_lossy()
                    .trim_start_matches('-')
                    .to_string()
            });
            let bytes = f.metadata().map(|m| m.len()).unwrap_or(0);
            out.push(Found {
                path,
                session_id,
                project,
                bytes,
            });
        }
    }
    out.sort_by(|a, b| (&a.project, &a.session_id).cmp(&(&b.project, &b.session_id)));
    out
}

/// 앞쪽 줄에서 작업 폴더(`cwd`)를 찾아 마지막 이름을 돌려준다
fn project_of(path: &Path) -> Option<String> {
    use std::io::BufRead;
    let f = fs::File::open(path).ok()?;
    for line in io::BufReader::new(f).lines().take(50) {
        let Ok(line) = line else { break };
        if let Ok(v) = serde_json::from_str::<Value>(&line)
            && let Some(cwd) = v.get("cwd").and_then(Value::as_str)
        {
            let name = Path::new(cwd).file_name()?.to_string_lossy().into_owned();
            return Some(name);
        }
    }
    None
}

/// 대화 파일 하나를 읽어 말 목록으로
pub fn read(path: &Path) -> io::Result<Vec<Turn>> {
    let raw = fs::read_to_string(path)?;
    Ok(raw.lines().filter_map(turn_of).collect())
}

static REMINDER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)<system-reminder>.*?</system-reminder>").expect("규칙"));

/// 앱이 끼워 넣은 글(사람이 친 말이 아니다)
const INSERTED: [&str; 8] = [
    "<command-name>",
    "<command-message>",
    "<command-args>",
    "<local-command-",
    "<bash-input>",
    "<bash-stdout>",
    "<bash-stderr>",
    "Caveat: The messages below",
];

fn turn_of(line: &str) -> Option<Turn> {
    let v: Value = serde_json::from_str(line).ok()?;
    let speaker = match v.get("type")?.as_str()? {
        "user" => Speaker::User,
        "assistant" => Speaker::Model,
        _ => return None,
    };
    let flag = |k: &str| v.get(k).and_then(Value::as_bool).unwrap_or(false);
    if flag("isMeta") || flag("isSidechain") || flag("isCompactSummary") {
        return None;
    }
    let uid = v.get("uuid")?.as_str()?.to_string();
    let at_ms = v
        .get("timestamp")
        .and_then(Value::as_str)
        .and_then(|t| t.parse::<jiff::Timestamp>().ok())
        .map(|t| t.as_millisecond().max(0) as u64)?;
    let content = v.get("message")?.get("content")?;
    let mut parts: Vec<&str> = Vec::new();
    match content {
        Value::String(s) => parts.push(s),
        Value::Array(blocks) => {
            for b in blocks {
                if b.get("type").and_then(Value::as_str) == Some("text")
                    && let Some(t) = b.get("text").and_then(Value::as_str)
                {
                    parts.push(t);
                }
            }
        }
        _ => return None,
    }
    let joined = parts.join("\n\n");
    let text = REMINDER.replace_all(&joined, "").trim().to_string();
    if text.is_empty()
        || text.starts_with("[Request interrupted")
        || INSERTED.iter().any(|p| text.starts_with(p))
    {
        return None;
    }
    Some(Turn {
        uid,
        at_ms,
        speaker,
        text,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use serde_json::json;

    use super::*;

    /// 시험용 대화 기록(실제 형식을 줄인 것)
    pub(crate) fn sample() -> String {
        let lines = [
            json!({"type":"user","uuid":"u1","timestamp":"2026-12-18T01:00:00.000Z","cwd":"/home/me/논문","sessionId":"s1",
                   "message":{"role":"user","content":"서론은 위치 인코딩 이야기로 시작하자. 내 키는 sk-ant-api03-AbCdEf0123456789"}}),
            json!({"type":"assistant","uuid":"a1","timestamp":"2026-12-18T01:00:05.000Z","isSidechain":false,
                   "message":{"role":"assistant","content":[{"type":"thinking","thinking":"속생각"},{"type":"text","text":"좋습니다. 긴 문맥 문제부터 꺼내죠."}]}}),
            json!({"type":"assistant","uuid":"a2","timestamp":"2026-12-18T01:00:06.000Z",
                   "message":{"role":"assistant","content":[{"type":"tool_use","id":"t1","name":"Read","input":{"file_path":"/x"}}]}}),
            json!({"type":"user","uuid":"u2","timestamp":"2026-12-18T01:00:07.000Z",
                   "message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"파일 내용"}]}}),
            json!({"type":"user","uuid":"u3","timestamp":"2026-12-18T01:00:08.000Z","isMeta":true,
                   "message":{"role":"user","content":"Caveat: 앱이 넣은 글"}}),
            json!({"type":"user","uuid":"u4","timestamp":"2026-12-18T01:00:09.000Z",
                   "message":{"role":"user","content":"<command-name>/clear</command-name>"}}),
            json!({"type":"user","uuid":"u5","timestamp":"2026-12-18T01:01:00.000Z",
                   "message":{"role":"user","content":[{"type":"text","text":"<system-reminder>끼운 글</system-reminder>\n결론은 마지막 절에."}]}}),
            json!({"type":"assistant","uuid":"a3","timestamp":"2026-12-18T01:01:01.000Z","isSidechain":true,
                   "message":{"role":"assistant","content":[{"type":"text","text":"하위 에이전트"}]}}),
            json!({"type":"summary","summary":"요약"}),
            json!({"type":"user","uuid":"u6","timestamp":"2026-12-18T01:02:00.000Z","isCompactSummary":true,
                   "message":{"role":"user","content":"이전 대화 요약"}}),
        ];
        let mut s: String = lines.iter().map(|l| format!("{l}\n")).collect();
        s.push_str("깨진 줄\n");
        s
    }

    #[test]
    fn keeps_only_what_people_and_the_model_said() {
        let dir = std::env::temp_dir().join(format!("yeobaek-cc-{}", std::process::id()));
        let proj = dir.join("-home-me-논문");
        fs::create_dir_all(proj.join("s1/subagents")).unwrap();
        fs::write(proj.join("s1.jsonl"), sample()).unwrap();
        fs::write(proj.join("s1/subagents/agent-x.jsonl"), sample()).unwrap();
        fs::write(proj.join("메모.txt"), "x").unwrap();

        let found = scan(&dir);
        assert_eq!(
            found.len(),
            1,
            "하위 에이전트 폴더와 다른 파일은 보지 않는다"
        );
        assert_eq!(found[0].project, "논문");
        assert_eq!(found[0].session_id, "s1");

        let turns = read(&found[0].path).unwrap();
        let said: Vec<(&str, Speaker, &str)> = turns
            .iter()
            .map(|t| (t.uid.as_str(), t.speaker, t.text.as_str()))
            .collect();
        assert_eq!(
            said,
            [
                (
                    "u1",
                    Speaker::User,
                    "서론은 위치 인코딩 이야기로 시작하자. 내 키는 sk-ant-api03-AbCdEf0123456789"
                ),
                ("a1", Speaker::Model, "좋습니다. 긴 문맥 문제부터 꺼내죠."),
                ("u5", Speaker::User, "결론은 마지막 절에."),
            ]
        );
        assert_eq!(turns[0].at_ms, 1_797_555_600_000);
        assert!(scan(&dir.join("없음")).is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }
}
