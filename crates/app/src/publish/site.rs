//! 글이 모이는 페이지: 목록(`index.html`), 글마다 폴더 하나, 목록의 원본(`posts.json`), 글꼴.
//!
//! - 스크립트가 없다. 읽는 사람의 브라우저는 이 사이트에서만 받는다(글꼴도 함께 둔다).
//! - 여기 쓰는 것은 모두 공개된다. 글, 제목, 소개, 날짜, 고른 작성 기록 말고는 아무것도 쓰지 않는다.
//! - 여백이 만들지 않은 것이 든 저장소에는 쓰지 않는다.

use std::path::Path;

use include_dir::{Dir, include_dir};
use serde::{Deserialize, Serialize};
use yeobaek_brain::config::Publish;

use super::git::{Repo, git};
use super::record::Line;
use super::support;
use crate::convert::Files;
use crate::convert::html::esc;
use crate::session::io_why;

const LIST: &str = "posts.json";
const VERSION: u32 = 1;
/// 글마다 담을 뿌리의 것
const COMMON: [&str; 5] = ["index.html", "style.css", ".nojekyll", LIST, "font"];
/// Pretendard를 글자 묶음 92개로 나눈 것. 읽는 사람은 글에 나온 묶음만 받는다
static FONT: Dir = include_dir!("$CARGO_MANIFEST_DIR/fonts/web/pretendard");
const STYLE: &str = include_str!("site.css");

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Post {
    /// 글의 기록과 이어 주는 번호. 처음 발행을 누른 때에서 나왔다
    pub id: String,
    /// 폴더 이름. 처음 발행한 날(`2026-12-29`, 같은 날 둘째는 `-2`)
    pub slug: String,
    pub title: String,
    #[serde(default)]
    pub about: String,
    pub date: String,
    #[serde(default)]
    pub updated: Option<String>,
    /// 이 글에는 후원 링크를 달지 않는다
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_support: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Site {
    pub version: u32,
    pub name: String,
    #[serde(default)]
    pub author: String,
    /// 후원 주소. 설정이 아니라 이것이 진짜다: 다른 컴퓨터에 남은 옛 주소가 되살아나지 않는다
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub support: String,
    /// 새 글이 앞
    #[serde(default)]
    pub posts: Vec<Post>,
}

/// 올릴 글 하나
pub struct Page<'a> {
    /// 본문 HTML. 그림은 파일 이름으로
    pub body: &'a str,
    pub record: &'a [Line],
    /// 올라간 것이 이 판인지 확인할 때 찾는 도장
    pub stamp: &'a str,
    pub pictures: &'a Files,
}

fn is_slug(s: &str) -> bool {
    s.len() >= 10
        && s.bytes()
            .enumerate()
            .all(|(i, b)| b.is_ascii_digit() && i != 4 && i != 7 || b == b'-')
}

/// `2026-12-29` → `2026년 12월 29일`
fn long_date(d: &str) -> String {
    match d.parse::<jiff::civil::Date>() {
        Ok(d) => format!("{}년 {}월 {}일", d.year(), d.month(), d.day()),
        Err(_) => esc(d),
    }
}

impl Site {
    pub fn new(name: &str, author: &str) -> Site {
        Site {
            version: VERSION,
            name: name.into(),
            author: author.into(),
            support: String::new(),
            posts: vec![],
        }
    }

    /// 여백이 만든 목록. 아직 없으면 `None`
    pub fn read(dir: &Path) -> Result<Option<Site>, String> {
        let bad = || "저장소의 posts.json을 읽지 못했습니다. 손으로 고쳤다면 되돌려 주세요";
        let raw = match std::fs::read_to_string(dir.join(LIST)) {
            Ok(s) => s,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("목록을 읽지 못했습니다: {}", io_why(&e))),
        };
        let site: Site = serde_json::from_str(&raw).map_err(|_| bad())?;
        if site.version > VERSION {
            return Err("더 새로운 여백이 만든 페이지입니다. 앱을 새 판으로 바꿔 주세요".into());
        }
        // 폴더 이름은 지우고 쓸 자리가 된다
        if site.posts.iter().any(|p| !is_slug(&p.slug)) {
            return Err(bad().into());
        }
        Ok(Some(site))
    }

    pub fn post(&self, id: &str) -> Option<&Post> {
        self.posts.iter().find(|p| p.id == id)
    }

    /// 글을 더하거나 고친다. 처음 발행한 날과 주소는 그대로다
    pub fn put(&mut self, id: &str, title: &str, about: &str, today: &str) -> Post {
        if let Some(p) = self.posts.iter_mut().find(|p| p.id == id) {
            p.title = title.into();
            p.about = about.into();
            p.updated = (p.date != today).then(|| today.into());
            return p.clone();
        }
        let taken = |s: &str| self.posts.iter().any(|p| p.slug == s);
        let mut slug = today.to_string();
        let mut n = 1;
        while taken(&slug) {
            n += 1;
            slug = format!("{today}-{n}");
        }
        let p = Post {
            id: id.into(),
            slug,
            title: title.into(),
            about: about.into(),
            date: today.into(),
            updated: None,
            no_support: false,
        };
        self.posts.insert(0, p.clone());
        p
    }

    /// 설정의 이름을 따른다. 바뀐 것이 있으면 참
    pub fn follow(&mut self, set: &Publish) -> bool {
        let changed = (&self.name, &self.author) != (&set.name, &set.author);
        self.name.clone_from(&set.name);
        self.author.clone_from(&set.author);
        changed
    }

    /// 이 컴퓨터의 사본. 아직 없으면 설정의 후원 주소로 시작한다
    pub fn or_new(site: Option<Site>, set: &Publish) -> Site {
        site.unwrap_or_else(|| Site {
            support: set.support.clone(),
            ..Site::new("", "")
        })
    }

    fn support(&self, post: &Post) -> String {
        if post.no_support {
            String::new()
        } else {
            support::html(&self.support)
        }
    }

    fn header(&self) -> String {
        let by = match self.author.as_str() {
            "" => String::new(),
            a => format!("<span>{}</span>", esc(a)),
        };
        format!(
            "<header><a href=\"../\">{}</a>{by}</header>",
            esc(&self.name)
        )
    }

    /// 글 한 쪽. `base`가 있으면 올릴 것, 없으면 미리보기(스타일을 안에 넣는다)
    pub fn page(&self, post: &Post, p: &Page, base: Option<&str>) -> String {
        let (title, about) = (esc(&post.title), esc(&post.about));
        let head = match base {
            None => format!("<style>{STYLE}</style>"),
            Some(base) => {
                let picture = p.pictures.first().map_or(String::new(), |(f, _)| {
                    let at = esc(&format!("{base}{}/{f}", post.slug));
                    format!("\n<meta property=\"og:image\" content=\"{at}\">")
                });
                let about = if about.is_empty() {
                    String::new()
                } else {
                    format!(
                        "\n<meta name=\"description\" content=\"{about}\">\n<meta property=\"og:description\" content=\"{about}\">"
                    )
                };
                format!(
                    "{}\n<meta name=\"yeobaek\" content=\"{}\">\n<meta property=\"og:type\" content=\"article\">\n<meta property=\"og:title\" content=\"{title}\">{about}{picture}",
                    links("../"),
                    p.stamp
                )
            }
        };
        let updated = post
            .updated
            .as_deref()
            .map_or(String::new(), |u| format!(", {}에 고침", long_date(u)));
        let when = format!(
            "<p class=\"when\"><time datetime=\"{}\">{}</time>{updated}</p>",
            esc(&post.date),
            long_date(&post.date)
        );
        document(
            &title,
            &head,
            &format!(
                "{}\n<main>\n<article>\n<h1>{title}</h1>\n{when}\n{}{}</article>\n{}</main>",
                self.header(),
                p.body,
                self.support(post),
                aside(p.record)
            ),
        )
    }

    fn index(&self) -> String {
        let name = esc(&self.name);
        let author = match self.author.as_str() {
            "" => String::new(),
            a => format!("<p>{}</p>\n", esc(a)),
        };
        let posts: String = self
            .posts
            .iter()
            .map(|p| {
                let about = match p.about.as_str() {
                    "" => String::new(),
                    a => format!("<p>{}</p>", esc(a)),
                };
                format!(
                    "<li><div><a href=\"{}/\">{}</a>{about}</div><time datetime=\"{}\">{}</time></li>\n",
                    esc(&p.slug),
                    esc(&p.title),
                    esc(&p.date),
                    long_date(&p.date)
                )
            })
            .collect();
        let list = if posts.is_empty() {
            "<p class=\"none\">아직 글이 없습니다.</p>\n".into()
        } else {
            format!("<ul class=\"posts\">\n{posts}</ul>\n")
        };
        let head = format!(
            "{}\n<meta property=\"og:type\" content=\"website\">\n<meta property=\"og:title\" content=\"{name}\">",
            links("")
        );
        document(
            &name,
            &head,
            &format!("<div class=\"top\">\n<h1>{name}</h1>\n{author}</div>\n{list}"),
        )
    }

    /// 목록과 함께 쓰는 것을 쓰고, 이름이나 후원 주소가 바뀌었으면 전에 올린 글의 머리와 끝도 고친다. 담을 경로를 준다
    pub fn write(&self, dir: &Path) -> Result<Vec<String>, String> {
        let mut paths: Vec<String> = COMMON.map(String::from).to_vec();
        put(dir, "index.html", self.index().as_bytes())?;
        put(dir, "style.css", STYLE.as_bytes())?;
        put(dir, ".nojekyll", b"")?;
        let list = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        put(dir, LIST, format!("{list}\n").as_bytes())?;
        for f in FONT.files() {
            put(dir, &format!("font/{}", f.path().display()), f.contents())?;
        }
        for p in &self.posts {
            let file = format!("{}/index.html", p.slug);
            let Ok(old) = std::fs::read_to_string(dir.join(&file)) else {
                continue;
            };
            let parts = old
                .split_once("<header>")
                .and_then(|(a, rest)| Some((a, rest.split_once("</header>")?.1)));
            if let Some((a, b)) = parts {
                let new = support::put(&format!("{a}{}{b}", self.header()), &self.support(p));
                put(dir, &file, new.as_bytes())?;
                paths.push(file);
            }
        }
        Ok(paths)
    }

    /// 글 폴더를 새로 쓴다. 전의 그림은 남기지 않는다
    pub fn write_post(&self, dir: &Path, post: &Post, p: &Page, base: &str) -> Result<(), String> {
        clear(dir, post)?;
        for (name, bytes) in p.pictures {
            put(dir, &format!("{}/{name}", post.slug), bytes)?;
        }
        let page = self.page(post, p, Some(base));
        put(dir, &format!("{}/index.html", post.slug), page.as_bytes())
    }
}

/// 글 폴더를 지운다
pub fn clear(dir: &Path, post: &Post) -> Result<(), String> {
    match std::fs::remove_dir_all(dir.join(&post.slug)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(failed(&e)),
        _ => Ok(()),
    }
}

fn failed(e: &std::io::Error) -> String {
    format!("페이지를 만들지 못했습니다: {}", io_why(e))
}

/// 달라졌을 때만 쓴다
fn put(dir: &Path, name: &str, bytes: &[u8]) -> Result<(), String> {
    let to = dir.join(name);
    if std::fs::read(&to).is_ok_and(|old| old == bytes) {
        return Ok(());
    }
    to.parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&to, bytes))
        .map_err(|e| failed(&e))
}

fn links(up: &str) -> String {
    // 이 사이트에서만 받고, 스크립트는 막는다
    format!(
        "<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'self'; font-src 'self'; img-src 'self'; base-uri 'none'; form-action 'none'\">\n<link rel=\"stylesheet\" href=\"{up}font/pretendard.css\">\n<link rel=\"stylesheet\" href=\"{up}style.css\">"
    )
}

fn document(title: &str, head: &str, body: &str) -> String {
    format!(
        "<!DOCTYPE html>\n<html lang=\"ko\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>{title}</title>\n{head}\n</head>\n<body>\n{body}\n</body>\n</html>\n"
    )
}

fn aside(record: &[Line]) -> String {
    if record.is_empty() {
        return String::new();
    }
    let rows: String = record
        .iter()
        .map(|l| {
            let parts: String = l
                .parts
                .iter()
                .map(|p| format!("<li>{}</li>", esc(p)))
                .collect();
            let parts = if parts.is_empty() {
                parts
            } else {
                format!("<ul>{parts}</ul>")
            };
            format!("<dt>{}</dt><dd>{}{parts}</dd>\n", l.name, esc(&l.value))
        })
        .collect();
    format!(
        "<aside aria-label=\"작성 기록\">\n<h2>작성 기록</h2>\n<dl>\n{rows}</dl>\n<p>쓴 사람의 컴퓨터에서 <a href=\"https://github.com/KangminNa/yeobaek\">여백</a>이 센 값입니다.</p>\n</aside>\n"
    )
}

/// 여백이 만든 저장소이거나 비어 있는가. 다른 것이 들어 있으면 쓰지 않는다
pub(super) fn check_ours(dir: &Path) -> Result<Option<Site>, String> {
    if let Some(s) = Site::read(dir)? {
        return Ok(Some(s));
    }
    // GitHub에서 만들 때 고를 수 있는 것과, Pages 설정이 만드는 것
    let known = |f: &str| {
        let f = f.to_lowercase();
        f.starts_with("readme")
            || f.starts_with("license")
            || [".gitignore", ".gitattributes", "cname", ".nojekyll"].contains(&f.as_str())
    };
    if git(dir, &["ls-files"])?.lines().all(known) {
        Ok(None)
    } else {
        Err("이 저장소에는 다른 것이 들어 있습니다. 섞이거나 덮어쓰지 않게 여기에는 올리지 않습니다. 새 저장소를 만들어 주세요".into())
    }
}

/// 페이지 주소. 저장소에 연결한 도메인(`CNAME`)이 있으면 그것
pub(super) fn base(repo: &Repo, dir: &Path) -> String {
    let own = std::fs::read_to_string(dir.join("CNAME")).unwrap_or_default();
    let own = own.trim().to_lowercase();
    let ok = own.contains('.')
        && own
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    if ok {
        format!("https://{own}/")
    } else {
        repo.site()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_are_dates_and_never_paths() {
        for ok in ["2026-12-29", "2026-12-29-2", "2026-12-29-13"] {
            assert!(is_slug(ok), "{ok}");
        }
        for bad in [
            "",
            "..",
            "font",
            "2026-12-29/..",
            "20261229aa",
            "2026/12/29",
            "2026-12-2",
        ] {
            assert!(!is_slug(bad), "{bad}");
        }
    }

    #[test]
    fn a_post_keeps_its_address_and_first_day() {
        let mut s = Site::new("이름", "");
        assert_eq!(s.put("a", "하나", "", "2026-12-29").slug, "2026-12-29");
        assert_eq!(s.put("b", "둘", "", "2026-12-29").slug, "2026-12-29-2");
        assert_eq!(s.put("a", "하나", "", "2026-12-29").updated, None);
        let p = s.put("a", "하나 고침", "소개", "2026-12-31");
        assert_eq!(
            (p.slug.as_str(), p.date.as_str()),
            ("2026-12-29", "2026-12-29")
        );
        assert_eq!(p.updated.as_deref(), Some("2026-12-31"));
        let order: Vec<_> = s.posts.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(order, ["b", "a"]);
    }

    #[test]
    fn names_and_words_are_text_not_html() {
        let bad = "<script>x</script>\"'&";
        let mut s = Site::new(bad, bad);
        let post = s.put("a", bad, bad, "2026-12-29");
        let line = Line {
            name: "출처",
            value: bad.into(),
            parts: vec![bad.into()],
        };
        let pictures = vec![("image-1.png".to_string(), vec![1])];
        let p = Page {
            body: "<p>본문</p>\n",
            record: &[line],
            stamp: "s",
            pictures: &pictures,
        };
        let page = s.page(&post, &p, Some("https://a.example/"));
        for h in [&page, &s.index()] {
            assert!(!h.contains("<script") && !h.contains("\"'&\""), "{h}");
            assert!(h.contains("default-src 'none'"));
        }
        assert!(page.contains("content=\"https://a.example/2026-12-29/image-1.png\""));
    }
}
