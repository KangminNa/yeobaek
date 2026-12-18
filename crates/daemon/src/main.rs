//! 여백: 쓰는 동안 옆에서 읽고 모으다가, 부를 때만 답한다. 문장은 쓰지 않는다.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

mod ask;
use yeobaek_library::Library;

#[derive(Parser)]
#[command(
    name = "yeobaek",
    version,
    about = "쓰는 동안 옆에서 모으고, 부르면 답하되, 대신 쓰지 않는다"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// 설치된 Claude Code를 찾거나, API 키를 OS 키체인에 저장한다
    Login,
    /// 글 파일을 지켜보며 신호를 모으고, 차면 자료를 모은다
    Watch { file: PathBuf },
    /// 무엇이든 묻는다. 답은 차단 함수를 거친다
    Ask {
        /// 이 글의 초안, 옆의 목적.txt, 고정한 결정을 함께 보낸다
        #[arg(long, short)]
        file: Option<PathBuf>,
        /// 이번만 쓸 모델("회사/모델"). 없으면 설정 파일의 [models] chat
        #[arg(long, short)]
        model: Option<String>,
        #[arg(required = true)]
        question: Vec<String>,
    },
    /// 두뇌 연결, 오늘 사용량, 쌓인 카드 수
    Status,
    /// Claude Code에 여백 도구를 MCP(stdio)로 연다
    Mcp,
    /// 서재 관리
    Library {
        #[command(subcommand)]
        command: LibraryCommand,
    },
    /// 지난 세션(Claude Code, claude.ai 내보내기)을 서재로 가져온다
    Import { source: PathBuf },
}

#[derive(Subcommand)]
enum LibraryCommand {
    /// 서재 뿌리를 정하고 하위 폴더(글, 자료, 세션)를 만든다. 기본 ~/여백
    Init { root: Option<PathBuf> },
}

fn main() -> ExitCode {
    match Cli::parse().command {
        Command::Library {
            command: LibraryCommand::Init { root },
        } => library_init(root),
        Command::Login => not_yet(9, "login"),
        Command::Watch { file } => not_yet(6, &format!("watch {}", file.display())),
        Command::Ask {
            file,
            model,
            question,
        } => ask::run(ask::Args {
            question: question.join(" "),
            file,
            model,
        }),
        Command::Status => not_yet(5, "status"),
        Command::Mcp => not_yet(10, "mcp"),
        Command::Import { source } => not_yet(9, &format!("import {}", source.display())),
    }
}

fn library_init(root: Option<PathBuf>) -> ExitCode {
    let Some(root) = root.or_else(default_root) else {
        eprintln!("HOME을 찾지 못했습니다. 서재 경로를 직접 주세요: yeobaek library init <경로>");
        return ExitCode::FAILURE;
    };
    match Library::init(root) {
        Ok(lib) => {
            println!("서재: {}", lib.root().display());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("서재를 만들지 못했습니다: {e}");
            ExitCode::FAILURE
        }
    }
}

fn default_root() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join("여백"))
}

fn not_yet(step: u8, what: &str) -> ExitCode {
    eprintln!("`{what}`는 아직 없습니다. 개발 순서 {step}단계에서 만듭니다 (docs/기획서.md).");
    ExitCode::from(2)
}
