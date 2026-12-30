//! 이 컴퓨터의 빈 git 저장소를 GitHub 삼아 올려 본다. 네트워크로 나가지 않는다.

use std::process::Command;

use yeobaek_core::edit::Via;

use super::*;
use crate::session::tests::{edit, session};

struct Desk {
    root: PathBuf,
    repo: Repo,
}

impl Drop for Desk {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn sh(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=남", "-c", "user.email=other@test.invalid"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

impl Desk {
    fn new(name: &str) -> Desk {
        let root = std::env::temp_dir().join(format!("yeobaek-pub-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        sh(&root, &["init", "-q", "--bare", "-b", "main", "far.git"]);
        let mut repo = Repo::parse("https://github.com/Kim/kim.github.io").unwrap();
        repo.remote = format!("file://{}/far.git", root.display());
        Desk { root, repo }
    }
    fn far(&self) -> PathBuf {
        self.root.join("far.git")
    }
    /// 컴퓨터 한 대의 앱 데이터 폴더
    fn dir(&self, pc: &str) -> PathBuf {
        folder(&self.root.join(pc), &self.repo)
    }
    fn files(&self) -> Vec<String> {
        sh(&self.far(), &["ls-tree", "-r", "--name-only", "main"])
            .lines()
            .filter(|f| !f.starts_with("font/"))
            .map(String::from)
            .collect()
    }
    fn read(&self, file: &str) -> String {
        sh(&self.far(), &["show", &format!("main:{file}")])
    }
    fn commit_other(&self, file: &str) {
        let dir = self.root.join("other");
        sh(
            &self.root,
            &["clone", "-q", self.far().to_str().unwrap(), "other"],
        );
        std::fs::write(dir.join(file), "남의 것").unwrap();
        sh(&dir, &["add", "-A"]);
        sh(&dir, &["commit", "-q", "-m", "x"]);
        sh(&dir, &["push", "-q", "origin", "HEAD:main"]);
    }
}

fn set() -> Publish {
    Publish {
        repo: "https://github.com/Kim/kim.github.io".into(),
        name: "나무 옆에서".into(),
        author: "강".into(),
        ..Default::default()
    }
}

fn ask(title: &str) -> PublishAsk {
    PublishAsk {
        title: title.into(),
        about: "소개".into(),
        charts: HashMap::new(),
        pick: Pick::of(&set()),
        support: true,
    }
}

fn draft(text: &str, title: &str, id: u64) -> Draft {
    let work = session(text).publish_work(&ask(title), &set()).unwrap();
    work.run(id).unwrap()
}

const DAY: &str = "2026-12-29";

#[test]
fn a_text_goes_up_changes_in_place_and_comes_down() {
    let d = Desk::new("up");
    let (set, dir) = (set(), d.dir("a"));
    let up = |t: &Draft, day: &str| t.publish(&set, &d.repo, &dir, day).unwrap();

    let mut one = draft("첫 문단이다.\n\n# 절\n둘째 <b>문단</b>이다.", "나무", 1);
    one.pictures = vec![("image-1.png".into(), vec![1, 2])];
    assert!(up(&one, DAY));
    let common = [".nojekyll", "index.html", "posts.json", "style.css"];
    let mut want: Vec<String> = common.map(String::from).to_vec();
    want.splice(
        1..1,
        ["2026-12-29/image-1.png", "2026-12-29/index.html"].map(String::from),
    );
    assert_eq!(d.files(), want);
    let page = d.read("2026-12-29/index.html");
    for has in [
        "<h1>나무</h1>",
        "<p>첫 문단이다.</p>",
        "<h2>절</h2>",
        "둘째 &lt;b&gt;문단&lt;/b&gt;이다.",
        "나무 옆에서</a><span>강</span>",
        one.stamp.as_str(),
        "https://kim.github.io/2026-12-29/image-1.png",
        "없음",
    ] {
        assert!(page.contains(has), "{has}\n{page}");
    }
    assert!(
        d.read("index.html")
            .contains("<a href=\"2026-12-29/\">나무</a>")
    );

    // 같은 것을 다시 올리면 커밋이 늘지 않는다
    assert!(!up(&one, DAY));

    // 다른 글, 그다음 첫 글을 고친다: 주소는 그대로, 옛 그림은 빠진다
    up(&draft("다른 글이다.", "골목", 2), DAY);
    up(&draft("고친 문단이다.", "나무와 골목", 1), "2026-12-31");
    assert!(!d.files().contains(&"2026-12-29/image-1.png".to_string()));
    let page = d.read("2026-12-29/index.html");
    assert!(page.contains("고친 문단이다.") && page.contains("2026년 12월 31일에 고침"));
    assert!(d.read("2026-12-29-2/index.html").contains("다른 글이다."));

    // 이름을 바꾸면 전에 올린 글의 머리도 바뀐다
    let new = Publish {
        name: "새 이름".into(),
        ..set.clone()
    };
    connect(&new, &d.repo, &dir).unwrap();
    for f in [
        "2026-12-29/index.html",
        "2026-12-29-2/index.html",
        "index.html",
    ] {
        let h = d.read(f);
        assert!(h.contains("새 이름") && !h.contains("나무 옆에서"), "{f}");
    }

    take_down(&new, &d.repo, &dir, "1").unwrap();
    assert!(!d.files().iter().any(|f| f.starts_with("2026-12-29/")));
    assert!(!d.read("index.html").contains("나무와 골목"));
    assert!(take_down(&new, &d.repo, &dir, "1").is_err());

    // 커밋에 이 컴퓨터의 이름과 이메일이 없다
    let who = sh(&d.far(), &["log", "--format=%an %ae %cn %ce", "main"]);
    let ours = "여백 publish@yeobaek.invalid 여백 publish@yeobaek.invalid";
    assert!(
        who.lines().count() >= 4 && who.lines().all(|l| l == ours),
        "{who}"
    );
}

#[test]
fn a_support_link_follows_its_address_everywhere() {
    const ONE: &str = "https://github.com/sponsors/kim";
    let d = Desk::new("support");
    let dir = d.dir("a");
    let with = |a: &str| Publish {
        support: a.into(),
        ..set()
    };
    let (first, second) = ("2026-12-29/index.html", "2026-12-29-2/index.html");
    let up = |id: u64, title: &str, on: bool, s: &Publish, pc: &str| {
        let mut one = draft("글이다.", title, id);
        one.support = on;
        one.publish(s, &d.repo, &d.dir(pc), DAY).unwrap()
    };

    // 주소가 없으면 아무것도 없다: 전의 판이 만든 것과 같다
    up(1, "하나", true, &set(), "a");
    assert!(!d.read(first).contains("<footer>") && !d.read("posts.json").contains("support"));

    // 주소를 적으면 이미 올린 글에도 붙는다. 끄고 올린 글에는 없다
    assert_eq!(connect(&with(ONE), &d.repo, &dir).unwrap(), ONE);
    up(2, "둘", false, &with(ONE), "a");
    let link = format!("<footer><a href=\"{ONE}\">");
    assert!(d.read(first).contains(&link) && !d.read(second).contains("<footer>"));
    assert!(!d.read("index.html").contains(ONE));

    // 다른 컴퓨터는 주소를 적지 않아도 저장소의 것을 따른다. 올려도 지우지 않는다
    assert_eq!(connect(&set(), &d.repo, &d.dir("b")).unwrap(), ONE);
    up(3, "셋", true, &set(), "b");
    assert!(d.read("2026-12-29-3/index.html").contains(&link));

    // 한쪽에서 바꾸면 모두 바뀌고, 옛 주소를 아는 컴퓨터가 올려도 되살아나지 않는다
    let new = "https://b.example/me";
    connect(&with(new), &d.repo, &d.dir("b")).unwrap();
    up(1, "하나 고침", true, &with(ONE), "a");
    let posts = [first, "2026-12-29-3/index.html"];
    for f in posts {
        let h = d.read(f);
        assert!(h.contains(new) && !h.contains(ONE), "{f}");
        assert_eq!(h.matches("<footer>").count(), 1, "{f}");
    }
    let a = address(&with(ONE), &d.root.join("a"), "support").unwrap();
    assert_eq!(a, new);

    // 비우면 모든 글에서 사라진다
    assert_eq!(connect(&set(), &d.repo, &dir).unwrap(), "");
    for f in posts {
        assert!(!d.read(f).contains("<footer>"), "{f}");
    }
    assert!(address(&set(), &d.root.join("a"), "support").is_err());
}

#[test]
fn a_repo_with_other_things_is_left_alone() {
    let d = Desk::new("other");
    let dir = d.dir("a");
    d.commit_other("README.md");
    draft("글이다.", "하나", 1)
        .publish(&set(), &d.repo, &dir, DAY)
        .unwrap();
    assert!(d.files().contains(&"README.md".to_string()));

    let d = Desk::new("other2");
    d.commit_other("index.html");
    let e = draft("글이다.", "하나", 1)
        .publish(&set(), &d.repo, &d.dir("a"), DAY)
        .unwrap_err();
    assert!(e.contains("다른 것이 들어 있습니다"), "{e}");
    assert!(connect(&set(), &d.repo, &d.dir("a")).is_err());
    assert_eq!(d.read("index.html"), "남의 것");
}

#[test]
fn two_computers_do_not_erase_each_other() {
    let d = Desk::new("two");
    let up = |id, pc: &str| {
        draft("글이다.", &format!("글 {id}"), id)
            .publish(&set(), &d.repo, &d.dir(pc), DAY)
            .unwrap()
    };
    up(1, "a");
    up(2, "b");
    up(3, "a");
    let index = d.read("index.html");
    assert!([1, 2, 3].iter().all(|n| index.contains(&format!("글 {n}"))));
}

#[cfg(unix)]
#[test]
fn a_refused_push_leaves_nothing_behind() {
    use std::os::unix::fs::PermissionsExt;
    let d = Desk::new("refused");
    let hook = |at: &Path| {
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, "#!/bin/sh\nexit 1\n").unwrap();
        std::fs::set_permissions(at, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    let far = d.far().join("hooks/pre-receive");
    hook(&far);
    let (one, dir) = (draft("글이다.", "하나", 1), d.dir("a"));
    let e = one.publish(&set(), &d.repo, &dir, DAY).unwrap_err();
    assert_eq!(e, git::Trouble::Denied.to_string());
    assert!(
        Site::read(&dir).unwrap().is_none(),
        "올라간 것으로 보이지 않는다"
    );

    // 까닭이 사라지면 그대로 올라간다. 이 컴퓨터의 훅은 돌지 않는다
    std::fs::remove_file(far).unwrap();
    hook(&dir.join(".git/hooks/pre-commit"));
    hook(&dir.join(".git/hooks/pre-push"));
    std::fs::write(dir.join(".git/index.lock"), "").unwrap();
    assert!(one.publish(&set(), &d.repo, &dir, DAY).unwrap());

    // 올린 뒤의 실패는 전에 올린 것을 그대로 보인다
    hook(&d.far().join("hooks/pre-receive"));
    let two = draft("둘째다.", "둘", 2);
    assert!(two.publish(&set(), &d.repo, &dir, DAY).is_err());
    assert_eq!(Site::read(&dir).unwrap().unwrap().posts.len(), 1);
}

#[test]
fn a_missing_repo_is_said_plainly() {
    let mut d = Desk::new("missing");
    d.repo.remote = format!("file://{}/none.git", d.root.display());
    let e = connect(&set(), &d.repo, &d.dir("a")).unwrap_err();
    assert_eq!(e, git::Trouble::NotFound.to_string());
}

#[test]
fn a_changed_sentence_or_no_title_is_not_sent() {
    let d = Desk::new("audit");
    let mut one = draft("글이다.", "하나", 1);
    one.audit.changed = 1;
    let e = one.publish(&set(), &d.repo, &d.dir("a"), DAY).unwrap_err();
    assert!(e.contains("문장이 1곳"), "{e}");
    let none = draft("글이다.", "  ", 1);
    assert!(none.check().is_err());
    assert!(!d.dir("a").exists());
}

#[test]
fn the_record_says_counts_and_never_the_deleted_words() {
    const H: u64 = 3_600_000;
    let mut s = session("");
    let first = "그늘은 벽을 식혔다[1].";
    s.record(&[edit(H, 0, "", "지운속마음", Via::Type)], None)
        .unwrap();
    s.record(&[edit(H + 9, 0, "지운속마음", "", Via::Delete)], None)
        .unwrap();
    s.record(&[edit(5 * H, 0, "", first, Via::Type)], None)
        .unwrap();
    let list = "\n\n[1] 나무 그늘, https://a.example/tree";
    let at = first.encode_utf16().count();
    s.record(&[edit(5 * H + 9, at, "", list, Via::Type)], None)
        .unwrap();
    let made = json!({"make": 1, "text": "", "sources": [{"title": "나무 그늘", "url": "https://a.example/tree/", "quote": "q"}]});
    s.store()
        .append_event(5 * H, kind::MADE, &made.to_string())
        .unwrap();

    let draft = s
        .publish_work(&ask("나무"), &set())
        .unwrap()
        .run(7)
        .unwrap();
    let parts: Vec<_> = draft
        .record
        .iter()
        .map(|l| (l.name, l.parts.clone()))
        .collect();
    assert_eq!(
        parts[0],
        ("쓴 기간", vec!["2번에 나누어 썼습니다".to_string()])
    );
    assert_eq!(draft.record[1].value, "1개");
    assert!(parts[1].1[0].starts_with("모두 여백이"), "{parts:?}");
    assert_eq!(parts[2].0, "AI에 쓴 토큰");

    let d = Desk::new("record");
    let dir = d.dir("a");
    draft.publish(&set(), &d.repo, &dir, DAY).unwrap();
    let all = d.read("2026-12-29/index.html") + &d.read("index.html") + &d.read("posts.json");
    assert!(all.contains("작성 기록"));
    for no in ["지운속마음", "/없음", d.root.to_str().unwrap()] {
        assert!(!all.contains(no), "{no}");
    }

    // 끄면 그 자리가 아예 없다
    let none = PublishAsk {
        pick: Pick {
            process: false,
            sources: false,
            tokens: false,
        },
        ..ask("나무")
    };
    let p = s
        .publish_work(&none, &set())
        .unwrap()
        .run(7)
        .unwrap()
        .preview(&set(), &d.root, DAY);
    assert!(!p.page.contains("<aside") && p.page.contains("그늘은 벽을"));
}

#[test]
fn the_same_text_keeps_its_page() {
    let d = Desk::new("same");
    let (set, data) = (set(), d.root.join("a"));
    let mut s = session("글이다.");
    let view = |s: &Session| view(s.publish_start(&set).unwrap(), &set, &data).unwrap();
    let v = view(&s);
    assert_eq!((v.here, v.posts.len()), (None, 0));
    assert_eq!(v.site.as_deref(), Some("https://kim.github.io/"));
    assert!(v.support_here && v.support.is_empty());

    let mut press = |now: u64, up: bool| {
        let one = s
            .publish_work(&ask("없음"), &set)
            .unwrap()
            .run(now)
            .unwrap();
        s.press_publish(&one, &d.repo, now).unwrap();
        if up {
            one.publish(&set, &d.repo, &d.dir("a"), DAY).unwrap();
        }
        one.id
    };
    // 누르고 올리지 못했으면 아직 올라간 글이 아니다. 다시 누르면 같은 번호다
    let id = press(10, false);
    assert_eq!(press(20, true), id);
    assert_eq!(press(30, true), id);
    let v = view(&s);
    assert_eq!(
        (v.here, v.posts.len(), v.about.as_str()),
        (Some(id), 1, "소개")
    );
    let (url, stamp) = published_at(s.publish_start(&set).unwrap(), &set, &data).unwrap();
    assert_eq!(url, "https://kim.github.io/2026-12-29/");
    assert!(d.read("2026-12-29/index.html").contains(&stamp));

    // 다른 저장소로 바꾸면 거기서는 처음 올리는 글이다
    let other = Publish {
        repo: "https://github.com/Kim/garden".into(),
        ..set.clone()
    };
    let start = s.publish_start(&other).unwrap();
    assert_eq!(super::view(start, &other, &data).unwrap().here, None);
}

#[test]
fn names_and_addresses_are_tidied_before_they_are_kept() {
    let p = |repo: &str, name: &str| {
        tidy(&Publish {
            repo: repo.into(),
            name: name.into(),
            ..Default::default()
        })
    };
    let ok = p(" github.com/Kim/garden.git/ ", "  나무\n옆 ").unwrap();
    assert_eq!(
        (ok.repo.as_str(), ok.name.as_str()),
        ("https://github.com/Kim/garden", "나무 옆")
    );
    assert_eq!(
        p("git@github.com:Kim/garden", "a").unwrap().repo,
        "git@github.com:Kim/garden.git"
    );
    assert!(p("Kim/garden", " ").is_err());
    assert!(p("https://a.example/x/y", "a").is_err());
    let bad = Publish {
        support: "http://a.example".into(),
        ..ok.clone()
    };
    assert!(tidy(&bad).is_err());
    let at = |w: &str| address(&ok, Path::new("/none"), w).unwrap();
    assert_eq!(at("pages"), "https://github.com/Kim/garden/settings/pages");
    assert_eq!(at("site"), "https://kim.github.io/garden/");
}
