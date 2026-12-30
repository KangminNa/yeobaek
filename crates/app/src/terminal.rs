//! CLI의 설치와 로그인을 터미널 창에서 대신 시작한다. 사용자가 단추를 누를 때만.
//!
//! 로그인은 그 CLI가 스스로 한다(브라우저를 연다). 여백은 정해 둔 명령을 적은 파일 하나를 터미널로 열 뿐이고,
//! 로그인 정보와 터미널에 나온 글은 받지 않는다. 화면이 보내는 것은 CLI의 이름표뿐이라 다른 명령은 돌릴 수 없다.

use std::path::{Path, PathBuf};
use std::process::Command;

/// 터미널에서 할 일. 명령은 모두 코드에 적어 둔 것이다(setup.rs의 `CLIS`)
pub(crate) struct Job<'a> {
    pub name: &'a str,
    /// 파일 이름에 쓴다
    pub id: &'a str,
    /// 아직 없으면 먼저 돌릴 설치 명령
    pub install: Option<Install<'a>>,
    /// 설치한 뒤 정말 생겼는지 볼 명령
    pub exe: &'a str,
    pub login: &'a str,
    /// 로그인할 때 알아 둘 것
    pub note: &'a str,
    /// 앱이 찾은 CLI의 폴더. 터미널의 PATH에 없을 수 있다
    pub dir: Option<PathBuf>,
}

pub(crate) enum Install<'a> {
    /// 공식 설치 명령
    Line(&'a str),
    /// npm 꾸러미
    Npm(&'a str),
}

const NODE: &str = "먼저 Node.js가 있어야 합니다. https://nodejs.org 에서 받아 설치한 뒤, 여백에서 단추를 다시 눌러 주세요.";
const NOT_INSTALLED: &str =
    "설치하지 못했습니다. 위에 나온 까닭을 보고, 여백에서 단추를 다시 눌러 주세요.";
const NOT_LOGGED_IN: &str = "로그인이 끝나지 않았습니다. 여백에서 단추를 다시 눌러 주세요.";
const DONE: &str = "끝났습니다. 이 창을 닫고 여백으로 돌아가세요.";

/// 터미널 창을 열어 돌린다. 창이 열린 것까지만 본다. 끝났는지는 CLI의 상태를 다시 물어 안다
pub(crate) fn open(job: &Job, dir: &Path) -> Result<(), String> {
    let failed = |_| {
        "터미널을 열지 못했습니다. \u{201c}터미널 명령 보기\u{201d}의 명령을 직접 붙여 넣어 주세요"
            .to_string()
    };
    let file = write(job, dir).map_err(failed)?;
    start(&file).map_err(failed)
}

/// 먼저 연 터미널이 아직 읽고 있을 수 있으므로 덮어쓰지 않고 새로 써서 바꿔 끼운다
fn write(job: &Job, dir: &Path) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let (ext, text) = if cfg!(windows) {
        // 윈도의 PowerShell은 표시(BOM)가 있어야 한글을 읽는다
        ("ps1", format!("\u{feff}{}", powershell(job)))
    } else {
        ("command", sh(job))
    };
    let file = dir.join(format!("yeobaek-{}.{ext}", job.id));
    let new = dir.join(format!(".yeobaek-{}.new", job.id));
    std::fs::write(&new, text)?;
    #[cfg(unix)]
    std::fs::set_permissions(&new, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    std::fs::rename(&new, &file)?;
    Ok(file)
}

#[cfg(target_os = "macos")]
fn start(file: &Path) -> std::io::Result<()> {
    let mut c = Command::new("open");
    c.args(["-a", "Terminal"]).arg(file);
    crate::open::launched(&mut c)
}

#[cfg(windows)]
fn start(file: &Path) -> std::io::Result<()> {
    let mut c = Command::new("powershell.exe");
    // 이 창에서만 이 파일을 돌리게 한다. 컴퓨터의 설정은 바꾸지 않는다
    c.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(file);
    // CREATE_NEW_CONSOLE
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x10);
    c.spawn().map(drop)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn start(file: &Path) -> std::io::Result<()> {
    let mut last = std::io::Error::from(std::io::ErrorKind::NotFound);
    for (terminal, flag) in [
        ("x-terminal-emulator", "-e"),
        ("gnome-terminal", "--"),
        ("konsole", "-e"),
        ("xterm", "-e"),
    ] {
        let mut c = Command::new(terminal);
        c.arg(flag).arg(file);
        match crate::open::launched(&mut c) {
            Ok(()) => return Ok(()),
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// 작은따옴표로 감싼 sh 글자
fn quoted(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

fn sh(job: &Job) -> String {
    let q = quoted;
    let mut path = String::new();
    if let Some(d) = &job.dir {
        path = format!("{}:", q(&d.to_string_lossy()));
    }
    let mut s = format!(
        "#!/bin/sh\n\
         # 여백이 만든 파일입니다. 단추를 누를 때마다 새로 씁니다. 지워도 됩니다.\n\
         PATH={path}\"$HOME/.local/bin:$HOME/.npm-global/bin:$PATH:/opt/homebrew/bin:/usr/local/bin\"\n\
         export PATH\n\
         close() {{ printf '\\n%s\\n' \"$1\" '(Enter를 누르면 닫힙니다)'; read -r _; exit \"$2\"; }}\n\
         cd \"$(mktemp -d)\" || exit 1\n\
         clear 2>/dev/null\n"
    );
    let say = |t: &str| format!("printf '%s\\n\\n' {}\n", q(t));
    if let Some(i) = &job.install {
        s += &say(&format!("{} 설치를 시작합니다.", job.name));
        match i {
            Install::Line(line) => s += &format!("{line}\n"),
            Install::Npm(package) => {
                s += &format!(
                    "command -v npm >/dev/null 2>&1 || close {} 1\n\
                     # 관리자 권한이 필요한 자리면 내 폴더에 깐다\n\
                     npm install -g {package} || npm install -g --prefix \"$HOME/.npm-global\" {package}\n",
                    q(NODE)
                )
            }
        }
        s += &format!(
            "hash -r\ncommand -v {} >/dev/null 2>&1 || close {} 1\necho\n",
            job.exe,
            q(NOT_INSTALLED)
        );
    }
    s += &say(&format!("{}에 로그인합니다. {}", job.name, job.note));
    s + &format!(
        "{} || close {} 1\nclose {} 0\n",
        job.login,
        q(NOT_LOGGED_IN),
        q(DONE)
    )
}

fn powershell(job: &Job) -> String {
    let q = |s: &str| format!("'{}'", s.replace('\'', "''"));
    let dir = job.dir.as_ref().map_or(String::new(), |d| {
        format!("{} + ';' + ", q(&d.to_string_lossy()))
    });
    // 방금 깐 Node.js는 앱이 물려준 PATH에 없을 수 있어 지금 값을 다시 읽는다
    let mut s = format!(
        "# 여백이 만든 파일입니다. 단추를 누를 때마다 새로 씁니다. 지워도 됩니다.\r\n\
         [Console]::OutputEncoding = [Text.Encoding]::UTF8\r\n\
         $env:Path = {dir}\"$HOME\\.local\\bin;$env:Path;\" + [Environment]::GetEnvironmentVariable('Path', 'Machine') + ';' + [Environment]::GetEnvironmentVariable('Path', 'User')\r\n\
         function Close-With($text, $code) {{ Write-Host ''; Write-Host $text; Read-Host '(Enter를 누르면 닫힙니다)' | Out-Null; exit $code }}\r\n"
    );
    let say = |t: &str| format!("Write-Host {}\r\nWrite-Host ''\r\n", q(t));
    if let Some(i) = &job.install {
        s += &say(&format!("{} 설치를 시작합니다.", job.name));
        match i {
            // 설치 명령이 스스로 끝내도(exit) 이 창은 남게 따로 띄운다
            Install::Line(line) => {
                s += &format!(
                    "powershell.exe -NoProfile -ExecutionPolicy Bypass -Command {}\r\n",
                    q(line)
                )
            }
            Install::Npm(package) => {
                s += &format!(
                    "if (-not (Get-Command npm -ErrorAction SilentlyContinue)) {{ Close-With {} 1 }}\r\n\
                     npm install -g {package}\r\n",
                    q(NODE)
                )
            }
        }
        s += &format!(
            "if (-not (Get-Command {} -ErrorAction SilentlyContinue)) {{ Close-With {} 1 }}\r\nWrite-Host ''\r\n",
            job.exe,
            q(NOT_INSTALLED)
        );
    }
    s += &say(&format!("{}에 로그인합니다. {}", job.name, job.note));
    s + &format!(
        "$global:LASTEXITCODE = 0\r\n{}\r\nif ($LASTEXITCODE -ne 0) {{ Close-With {} 1 }}\r\nClose-With {} 0\r\n",
        job.login,
        q(NOT_LOGGED_IN),
        q(DONE)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job<'a>(install: Option<Install<'a>>, login: &'a str) -> Job<'a> {
        Job {
            name: "시험",
            id: "test",
            install,
            exe: "yb-fake",
            login,
            note: "브라우저가 열립니다.",
            dir: None,
        }
    }

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("yeobaek-term-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// 파일을 터미널 대신 여기서 돌린다. 나온 글과 끝난 값
    #[cfg(unix)]
    fn run(job: &Job, home: &Path) -> (String, i32) {
        let file = write(job, &home.join("앱 자료")).unwrap();
        let out = Command::new("sh")
            .arg(file)
            .env("HOME", home)
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", home.join("bin").display()),
            )
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        (
            String::from_utf8_lossy(&out.stdout).into_owned(),
            out.status.code().unwrap(),
        )
    }

    #[cfg(unix)]
    #[test]
    fn installs_and_then_logs_in() {
        let d = folder("installs");
        let line = "mkdir -p \"$HOME/.local/bin\"; printf '#!/bin/sh\\necho \"로그인: $*\"\\n' > \"$HOME/.local/bin/yb-fake\"; chmod +x \"$HOME/.local/bin/yb-fake\"";
        let (out, code) = run(&job(Some(Install::Line(line)), "yb-fake auth login"), &d);
        assert_eq!(code, 0, "{out}");
        let at = |s: &str| out.find(s).unwrap_or_else(|| panic!("{s} 없음: {out}"));
        assert!(at("설치를 시작합니다") < at("로그인: auth login"));
        assert!(at("로그인: auth login") < at(DONE));
        // 두 번째에는 있던 것으로 로그인만 한다
        let (out, code) = run(&job(None, "yb-fake again"), &d);
        assert_eq!(code, 0);
        assert!(
            !out.contains("설치") && out.contains("로그인: again"),
            "{out}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn says_what_went_wrong_and_stops() {
        let d = folder("fails");
        let (out, code) = run(&job(Some(Install::Line("false")), "echo 로그인함"), &d);
        assert_eq!(code, 1);
        assert!(
            out.contains(NOT_INSTALLED) && !out.contains("로그인함"),
            "{out}"
        );
        let (out, code) = run(&job(None, "false"), &d);
        assert_eq!(code, 1);
        assert!(out.contains(NOT_LOGGED_IN) && !out.contains(DONE), "{out}");
    }

    #[cfg(unix)]
    #[test]
    fn npm_falls_back_to_my_own_folder() {
        let d = folder("npm");
        let bin = d.join("bin");
        std::fs::create_dir(&bin).unwrap();
        // 첫 자리에는 권한이 없고, 내 폴더를 말하면 깐다
        let npm = bin.join("npm");
        // 여기서 직접 쓰면 다른 시험이 띄운 프로세스가 연 채로 물려받아 실행이 거절될 때가 있다
        let ok = Command::new("sh")
            .args(["-c", "printf '%s' \"$1\" > \"$0\"; chmod +x \"$0\""])
            .arg(&npm)
            .arg("#!/bin/sh\n[ \"$3\" = --prefix ] || exit 243\nmkdir -p \"$4/bin\"\nprintf '#!/bin/sh\\necho \"됨 $5\"\\n' > \"$4/bin/yb-fake\"\nchmod +x \"$4/bin/yb-fake\"\n")
            .status()
            .unwrap();
        assert!(ok.success());
        let (out, code) = run(&job(Some(Install::Npm("@a/b")), "yb-fake"), &d);
        assert_eq!(code, 0, "{out}");
        assert!(out.contains("됨"), "{out}");
    }

    #[test]
    fn folder_names_stay_text() {
        let mut j = job(None, "yb-fake");
        j.dir = Some("/내 '폴더'/$(touch x)".into());
        assert!(sh(&j).contains(r"PATH='/내 '\''폴더'\''/$(touch x)':"));
        assert!(powershell(&j).contains("'/내 ''폴더''/$(touch x)' + ';'"));
    }

    /// 진짜 터미널 창을 연다. 맥과 윈도에서는 설치 파일을 만들 때 돌린다(app.yml)
    #[test]
    #[ignore = "창을 연다"]
    fn real_terminal() {
        let d = folder("real");
        let mark = d.join("되었다.txt");
        let line = if cfg!(windows) {
            format!("Set-Content -Path '{}' -Value ok", mark.display())
        } else {
            format!("echo ok > '{}'", mark.display())
        };
        // 설치 명령이 스스로 끝내도(윈도의 exit) 이어서 로그인까지 간다
        let install = if cfg!(windows) { "exit 3" } else { "false" };
        let mut j = job(Some(Install::Line(install)), &line);
        j.exe = if cfg!(windows) { "cmd" } else { "ls" };
        open(&j, &d.join("앱 자료")).unwrap();
        for _ in 0..60 {
            if mark.exists() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        panic!("30초 안에 터미널에서 돌지 않았다");
    }
}
