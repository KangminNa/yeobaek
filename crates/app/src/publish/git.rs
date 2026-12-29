//! 컴퓨터에 있는 `git`을 부른다. 앱은 GitHub 열쇠를 갖지도 묻지도 않는다: `git`이 전부터 쓰던 로그인을 그대로 쓴다.
//!
//! - git이 준 글은 화면과 기록에 옮기지 않는다(주소에 든 열쇠나 이름이 섞일 수 있다). 종류만 골라 우리말로 알린다.
//! - 커밋의 이름과 이메일은 사용자의 git 설정을 쓰지 않는다: 공개 저장소에 개인 이메일이 남지 않게.
//! - 사용자의 훅과 서명 설정은 끈다.

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::session::io_why;

const LOCAL: Duration = Duration::from_secs(60);
/// 처음 올릴 때는 글꼴까지 3MB쯤 간다. 느린 회선도 기다린다
const REMOTE: Duration = Duration::from_secs(300);

const WHO: &str = "여백";
/// `.invalid`는 없는 주소로 정해진 이름이다. 누구의 이메일도 아니다
const MAIL: &str = "publish@yeobaek.invalid";

/// 글을 모으는 GitHub 저장소
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repo {
    pub owner: String,
    pub name: String,
    /// git에 주는 주소
    pub remote: String,
}

impl Repo {
    /// `https://github.com/이름/저장소`, `git@github.com:이름/저장소.git`, `이름/저장소`를 받는다.
    /// 다른 주소는 받지 않는다: 이름과 저장소는 명령의 인자와 페이지 주소가 된다
    pub fn parse(address: &str) -> Result<Repo, String> {
        const HOW: &str =
            "GitHub 저장소 주소를 적어 주세요. 예: https://github.com/이름/이름.github.io";
        let a = address.trim().trim_end_matches('/');
        let (ssh, rest) = if let Some(r) = a
            .strip_prefix("git@github.com:")
            .or_else(|| a.strip_prefix("ssh://git@github.com/"))
        {
            (true, r)
        } else {
            let r = a
                .strip_prefix("https://")
                .or_else(|| a.strip_prefix("http://"))
                .map_or(Some(a), |r| {
                    r.strip_prefix("www.")
                        .unwrap_or(r)
                        .strip_prefix("github.com/")
                });
            (false, r.ok_or(HOW)?)
        };
        let rest = rest.strip_prefix("github.com/").unwrap_or(rest);
        let (owner, name) = rest.split_once('/').ok_or(HOW)?;
        let name = name.strip_suffix(".git").unwrap_or(name);
        let ok = |s: &str, max: usize, more: &str| {
            !s.is_empty()
                && s.len() <= max
                && !s.starts_with(['-', '.'])
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || more.contains(c))
        };
        if !ok(owner, 39, "-") || !ok(name, 100, "-._") {
            return Err(HOW.into());
        }
        Ok(Repo {
            remote: if ssh {
                format!("git@github.com:{owner}/{name}.git")
            } else {
                format!("https://github.com/{owner}/{name}.git")
            },
            owner: owner.into(),
            name: name.into(),
        })
    }

    /// GitHub Pages의 주소. 끝에 `/`가 있다
    pub fn site(&self) -> String {
        let host = format!("{}.github.io", self.owner.to_lowercase());
        if self.name.to_lowercase() == host {
            format!("https://{host}/")
        } else {
            format!("https://{host}/{}/", self.name)
        }
    }

    /// GitHub에서 보는 주소
    pub fn home(&self) -> String {
        format!("https://github.com/{}/{}", self.owner, self.name)
    }
}

/// 안 된 까닭
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trouble {
    NoGit,
    NotFound,
    Login,
    Denied,
    Network,
    /// 그사이 저장소가 바뀌었다
    Moved,
    Slow,
    Other,
}

impl std::fmt::Display for Trouble {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Trouble::NoGit if cfg!(target_os = "macos") => {
                "이 컴퓨터에 git이 없습니다. 터미널에서 xcode-select --install 을 한 번 실행해 주세요"
            }
            Trouble::NoGit => "이 컴퓨터에 git이 없습니다. git-scm.com에서 받아 깔아 주세요",
            Trouble::NotFound => {
                "저장소를 찾지 못했습니다. 주소가 맞는지, GitHub에 그 저장소를 만들었는지 보세요"
            }
            Trouble::Login => {
                "GitHub에 로그인되어 있지 않습니다. 터미널에서 gh auth login 을 하거나, 이 저장소에 git push 가 되게 한 뒤 다시 해 주세요. 여백은 로그인 정보를 받지 않습니다"
            }
            Trouble::Denied => {
                "GitHub이 올리기를 거절했습니다. 이 저장소에 쓸 수 있는 계정으로 로그인했는지, 브랜치 보호를 켰는지 보세요"
            }
            Trouble::Network => "GitHub에 연결하지 못했습니다. 인터넷 연결을 보고 다시 해 주세요",
            Trouble::Moved => "그사이 저장소가 바뀌었습니다. 다시 눌러 주세요",
            Trouble::Slow => "GitHub이 오래 답하지 않아 그만두었습니다. 다시 해 주세요",
            Trouble::Other => "git이 일을 마치지 못했습니다. 저장소 주소와 GitHub 상태를 보고 다시 해 주세요",
        })
    }
}

impl From<Trouble> for String {
    fn from(t: Trouble) -> String {
        t.to_string()
    }
}

/// git이 준 글(영어, `LC_ALL=C`)에서 까닭을 고른다
fn why(said: &str) -> Trouble {
    let s = said.to_lowercase();
    let has = |l: &[&str]| l.iter().any(|w| s.contains(w));
    if has(&["xcode-select", "no developer tools"]) {
        Trouble::NoGit
    } else if has(&[
        "non-fast-forward",
        "fetch first",
        "cannot lock ref",
        "stale info",
    ]) {
        Trouble::Moved
    } else if has(&[
        "repository not found",
        "does not appear to be a git repository",
        "does not exist",
    ]) {
        Trouble::NotFound
    } else if has(&[
        "could not read username",
        "could not read password",
        "authentication failed",
        "invalid username or",
        "permission denied (publickey",
        "host key verification failed",
        "terminal prompts disabled",
    ]) {
        Trouble::Login
    } else if has(&[
        "denied to",
        "error: 403",
        "remote rejected",
        "protected branch",
        "write access",
        "permission denied",
    ]) {
        Trouble::Denied
    } else if has(&[
        "could not resolve",
        "couldn't connect",
        "failed to connect",
        "connection",
        "timed out",
        "network is unreachable",
        "ssl",
        "rpc failed",
        "unable to access",
    ]) {
        Trouble::Network
    } else {
        Trouble::Other
    }
}

fn command(dir: &Path, args: &[&str]) -> Command {
    let mut c = Command::new("git");
    // 창에서 켠 맥 앱의 PATH에는 Homebrew가 없다. 로그인 도우미(gh)가 거기 있을 수 있다
    let mut path: Vec<_> =
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).collect();
    path.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(Into::into));
    if let Ok(p) = std::env::join_paths(path) {
        c.env("PATH", p);
    }
    // 여백을 켠 곳이 다른 저장소의 훅 안이어도 이 폴더만 본다
    for k in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_NAMESPACE",
        "GIT_TRACE",
        "GIT_CURL_VERBOSE",
    ] {
        c.env_remove(k);
    }
    for k in ["GIT_AUTHOR", "GIT_COMMITTER"] {
        c.env(format!("{k}_NAME"), WHO)
            .env(format!("{k}_EMAIL"), MAIL)
            .env_remove(format!("{k}_DATE"));
    }
    c.env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .arg("-C")
        .arg(dir);
    for set in [
        "core.hooksPath=/dev/null",
        "commit.gpgSign=false",
        "core.autocrlf=false",
        "core.safecrlf=false",
        "init.defaultBranch=main",
        "push.followTags=false",
        "advice.detachedHead=false",
    ] {
        c.args(["-c", set]);
    }
    c.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // 창 앱이 부르면 검은 콘솔 창이 떴다 사라진다(CREATE_NO_WINDOW)
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000);
    c
}

/// 부르고 나온 글을 준다. 오래 걸리면 끝낸다
pub(super) fn git(dir: &Path, args: &[&str]) -> Result<String, Trouble> {
    let far = ["fetch", "push", "ls-remote"].contains(&args[0]);
    run(command(dir, args), if far { REMOTE } else { LOCAL })
}

fn run(mut c: Command, limit: Duration) -> Result<String, Trouble> {
    let mut child = c.spawn().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => Trouble::NoGit,
        _ => Trouble::Other,
    })?;
    let read = |pipe: Option<Box<dyn Read + Send>>| {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut all = Vec::new();
            if let Some(mut p) = pipe {
                let _ = p.read_to_end(&mut all);
            }
            let _ = tx.send(String::from_utf8_lossy(&all).into_owned());
        });
        rx
    };
    let out = read(child.stdout.take().map(|p| Box::new(p) as _));
    let said = read(child.stderr.take().map(|p| Box::new(p) as _));
    let end = Instant::now() + limit;
    let ok = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s.success(),
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Trouble::Slow);
            }
        }
    };
    // git은 끝났는데 뒤에 남은 도우미가 출력을 쥐고 있을 수 있다. 오래 기다리지 않는다
    let text =
        |rx: mpsc::Receiver<String>| rx.recv_timeout(Duration::from_secs(5)).unwrap_or_default();
    if ok {
        Ok(text(out))
    } else {
        Err(why(&text(said)))
    }
}

/// 원격과 똑같은 사본을 `dir`에 둔다. 올리지 못하고 남은 것은 버린다: 진짜는 늘 저장소에 있다.
/// 올릴 브랜치(저장소의 기본 브랜치)를 돌려준다. `dir`은 여백만 쓰는 폴더다
pub(super) fn mirror(repo: &Repo, dir: &Path) -> Result<String, String> {
    std::fs::create_dir_all(dir)
        .map_err(|e| format!("발행 폴더를 만들지 못했습니다: {}", io_why(&e)))?;
    // 올리다 꺼졌으면 잠금 파일이 남아 다음부터 늘 실패한다
    for f in ["index.lock", "shallow.lock", "HEAD.lock", "config.lock"] {
        let _ = std::fs::remove_file(dir.join(".git").join(f));
    }
    git(dir, &["init", "-q"])?;
    if git(dir, &["remote", "set-url", "origin", &repo.remote]).is_err() {
        git(dir, &["remote", "add", "origin", &repo.remote])?;
    }
    let told = git(dir, &["ls-remote", "--symref", "origin", "HEAD"])?;
    let head = told
        .lines()
        .find_map(|l| l.strip_prefix("ref: refs/heads/")?.strip_suffix("\tHEAD"));
    let branch = head.unwrap_or("main").to_string();
    let full = format!("refs/heads/{branch}");
    git(dir, &["symbolic-ref", "HEAD", &full])?;
    if head.is_some() {
        git(
            dir,
            &["fetch", "-q", "--depth", "1", "--no-tags", "origin", &full],
        )?;
        git(dir, &["reset", "-q", "--hard", "FETCH_HEAD"])?;
    } else {
        // 아직 아무것도 없는 저장소. 전에 올리려다 만 것이 있으면 버린다
        if git(dir, &["rev-parse", "-q", "--verify", "HEAD"]).is_ok() {
            git(dir, &["update-ref", "-d", &full])?;
        }
        git(dir, &["read-tree", "--empty"])?;
        let _ = std::fs::remove_file(dir.join(".git/FETCH_HEAD"));
    }
    git(dir, &["clean", "-ffdxq"])?;
    Ok(branch)
}

/// 이 경로들만 담아 커밋하고 올린다. 달라진 것이 없으면 거짓
pub(super) fn send(
    dir: &Path,
    branch: &str,
    paths: &[String],
    what: &str,
) -> Result<bool, Trouble> {
    // 사용자의 무시 목록에 걸려도 담는다
    let mut add = vec!["add", "-A", "-f", "--"];
    add.extend(paths.iter().map(String::as_str));
    git(dir, &add)?;
    if git(dir, &["diff", "--cached", "--name-only"])?.is_empty() {
        return Ok(false);
    }
    git(dir, &["commit", "-q", "--no-verify", "-m", what])?;
    let to = format!("HEAD:refs/heads/{branch}");
    git(dir, &["push", "-q", "origin", &to])?;
    Ok(true)
}

/// 올리지 못했다. 사본을 저장소와 같던 때로 되돌린다
pub(super) fn undo(dir: &Path) {
    let back = if git(dir, &["rev-parse", "-q", "--verify", "FETCH_HEAD"]).is_ok() {
        git(dir, &["reset", "-q", "--hard", "FETCH_HEAD"])
    } else {
        git(dir, &["read-tree", "--empty"])
    };
    let _ = back.and_then(|_| git(dir, &["clean", "-ffdxq"]));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_github_addresses_and_their_pages() {
        let of = |a: &str| Repo::parse(a).unwrap();
        for a in [
            "https://github.com/Kim/kim.github.io",
            "https://github.com/Kim/kim.github.io.git/",
            "github.com/Kim/kim.github.io",
            " Kim/kim.github.io ",
        ] {
            assert_eq!(of(a).site(), "https://kim.github.io/", "{a}");
            assert_eq!(of(a).remote, "https://github.com/Kim/kim.github.io.git");
        }
        let ssh = of("git@github.com:Kim/Garden.git");
        assert_eq!(ssh.site(), "https://kim.github.io/Garden/");
        assert_eq!(ssh.remote, "git@github.com:Kim/Garden.git");
        assert_eq!(ssh.home(), "https://github.com/Kim/Garden");
        for bad in [
            "",
            "kim",
            "https://gitlab.com/kim/garden",
            "https://github.com.evil.example/kim/garden",
            "https://kim:secret@github.com/kim/garden",
            "https://github.com/kim/garden/tree/main",
            "--upload-pack=x/y",
            "kim/..",
            "kim/gar den",
            "file:///etc/x",
            "ext::sh -c x/y",
        ] {
            assert!(Repo::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn git_words_become_a_kind_and_are_not_repeated() {
        for (said, t) in [
            (
                "remote: Repository not found.\nfatal: repository 'https://github.com/a/b.git/' not found",
                Trouble::NotFound,
            ),
            (
                "fatal: could not read Username for 'https://github.com': terminal prompts disabled",
                Trouble::Login,
            ),
            (
                "git@github.com: Permission denied (publickey).\nfatal: Could not read from remote repository.",
                Trouble::Login,
            ),
            (
                "remote: Permission to a/b.git denied to c.\nfatal: unable to access 'https://github.com/a/b.git/': The requested URL returned error: 403",
                Trouble::Denied,
            ),
            (
                "fatal: unable to access 'https://github.com/a/b.git/': Could not resolve host: github.com",
                Trouble::Network,
            ),
            (
                " ! [rejected]        HEAD -> main (fetch first)\nerror: failed to push some refs",
                Trouble::Moved,
            ),
            (
                " ! [remote rejected] HEAD -> main (protected branch hook declined)",
                Trouble::Denied,
            ),
            (
                "xcode-select: note: No developer tools were found, requesting install.",
                Trouble::NoGit,
            ),
            ("https://kim:ghp_secret@github.com what", Trouble::Other),
        ] {
            assert_eq!(why(said), t, "{said}");
            assert!(!t.to_string().contains("secret"));
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_stuck_git_is_ended() {
        let mut c = Command::new("sleep");
        c.arg("30").stdout(Stdio::piped()).stderr(Stdio::piped());
        let start = Instant::now();
        assert_eq!(run(c, Duration::from_millis(200)), Err(Trouble::Slow));
        assert!(start.elapsed() < Duration::from_secs(5));
        let none = Command::new("yeobaek-no-such-git");
        assert_eq!(run(none, LOCAL), Err(Trouble::NoGit));
    }
}
