//! 발행: 글을 내 GitHub 저장소(GitHub Pages)에 올려 내 글만 모이는 페이지를 만든다. 서버도 로그인도 없다.
//!
//! - 문장은 바꾸지 않는다. 본문은 블로그 변환([`crate::convert`])의 것 그대로이고, 문장이 달라졌으면 올리지 않는다.
//! - 누를 때만 올린다. 진짜는 늘 저장소에 있고, 이 컴퓨터의 사본([`folder`])은 그때마다 저장소와 똑같이 맞춘다.
//!   그래서 올리다 실패해도 반쯤 된 것이 남지 않고, 다른 컴퓨터에서 올린 글도 지우지 않는다.
//! - 어느 글이 어느 쪽인지는 글의 기록이 안다(이벤트 `published`의 번호). 공개되는 곳에는 이 컴퓨터의 경로를 쓰지 않는다.

pub mod git;
mod record;
pub mod site;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};
use serde_json::json;
use yeobaek_brain::config::Publish;
use yeobaek_core::text::one_line;
use yeobaek_store::kind;

use crate::convert::html::body_of;
use crate::convert::{Audit, ConvertAsk, Files, Format, Job};
use crate::session::{Session, err};

use self::git::{Repo, mirror, send};
use self::record::Line;
use self::site::{Page, Post, Site, base, check_ours, clear};

const NAME_CHARS: usize = 60;
const TITLE_CHARS: usize = 200;
const ABOUT_CHARS: usize = 200;

/// 붙일 작성 기록
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pick {
    pub process: bool,
    pub sources: bool,
    pub tokens: bool,
}

impl Pick {
    pub fn of(p: &Publish) -> Pick {
        Pick {
            process: p.process,
            sources: p.sources,
            tokens: p.tokens,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct PublishAsk {
    pub title: String,
    #[serde(default)]
    pub about: String,
    /// 도표 블록 번호 → 화면이 그린 PNG(base64)
    #[serde(default)]
    pub charts: HashMap<i64, String>,
    pub pick: Pick,
}

/// 발행 화면이 처음 보일 것
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PublishView {
    /// 정하지 않았으면 비어 있다
    pub repo: String,
    pub name: String,
    pub author: String,
    pub pick: Pick,
    /// 페이지 주소
    pub site: Option<String>,
    pub posts: Vec<PostView>,
    /// 이 글이 올라가 있으면 그 번호
    pub here: Option<String>,
    pub title: String,
    pub about: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PostView {
    pub id: String,
    pub title: String,
    pub date: String,
    pub updated: Option<String>,
    pub url: String,
}

/// 올리기 전에 보는 것
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PublishPreview {
    /// HTML 문서 하나(스크립트 없음). 화면은 막아 둔 틀(sandbox)에 넣는다
    pub page: String,
    pub audit: Audit,
    pub blanks: Vec<String>,
    pub before: Vec<String>,
}

/// 글에서 모은 것. 글의 사본이라 오래 걸려도 쓰기를 막지 않는다
pub struct Work {
    job: Job,
    title: String,
    about: String,
    record: Vec<Line>,
    /// 전에 발행을 눌렀을 때의 번호
    id: Option<String>,
}

/// 올릴 수 있게 만든 것
pub struct Draft {
    pub audit: Audit,
    blanks: Vec<String>,
    before: Vec<String>,
    title: String,
    about: String,
    body: String,
    /// 그림을 안에 넣은 본문(미리보기)
    rich: String,
    pictures: Files,
    record: Vec<Line>,
    stamp: String,
    pub id: String,
}

/// 글의 기록에 남기는 것
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Pressed {
    repo: String,
    id: String,
    #[serde(default)]
    about: String,
    #[serde(default)]
    stamp: String,
}

fn cut(s: &str, max: usize) -> String {
    one_line(s).chars().take(max).collect()
}

/// 저장소마다 사본을 두는 폴더(앱 데이터 폴더 아래)
pub fn folder(data: &Path, repo: &Repo) -> PathBuf {
    data.join("site").join(&repo.owner).join(&repo.name)
}

/// 사본은 한 번에 하나만 만진다
fn alone() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(|e| e.into_inner())
}

/// 이름을 확인한다. 저장소 주소는 [`Repo::parse`]
pub fn tidy(p: &Publish) -> Result<Publish, String> {
    let name = cut(&p.name, NAME_CHARS);
    if name.is_empty() {
        return Err("페이지 이름을 적어 주세요".into());
    }
    let repo = Repo::parse(&p.repo)?;
    Ok(Publish {
        // SSH로 쓰는 사람은 그 주소 그대로 둔다: git이 쓰는 로그인이 다르다
        repo: if repo.remote.starts_with("git@") {
            repo.remote
        } else {
            repo.home()
        },
        name,
        author: cut(&p.author, NAME_CHARS),
        ..p.clone()
    })
}

impl Session {
    fn pressed(&self, repo: &str) -> Result<Option<Pressed>, String> {
        let rows = self
            .store
            .recent_events(&[kind::PUBLISHED], 100)
            .map_err(err)?;
        Ok(rows
            .iter()
            .rev()
            .filter_map(|r| serde_json::from_str::<Pressed>(&r.data).ok())
            .find(|p| p.repo == repo))
    }

    /// 화면에 보일 것 가운데 글의 기록에 있는 것. 나머지는 [`view`]
    pub fn publish_start(&self, set: &Publish) -> Result<Start, String> {
        Ok(Start {
            title: self.convert_start()?.title,
            pressed: match Repo::parse(&set.repo) {
                Ok(r) => self.pressed(&r.home())?,
                Err(_) => None,
            },
        })
    }

    /// 올릴 거리를 모은다(글, 블록, 작성 기록의 사본)
    pub fn publish_work(&self, ask: &PublishAsk, set: &Publish) -> Result<Work, String> {
        let title = cut(&ask.title, TITLE_CHARS);
        Ok(Work {
            job: self.convert_job(&ConvertAsk {
                format: Format::Html,
                title: title.clone(),
                charts: ask.charts.clone(),
                paper: None,
                save: false,
            })?,
            title,
            about: cut(&ask.about, ABOUT_CHARS),
            record: self.writing_record(&ask.pick, &TimeZone::system())?,
            id: match Repo::parse(&set.repo) {
                Ok(r) => self.pressed(&r.home())?.map(|p| p.id),
                Err(_) => None,
            },
        })
    }

    /// 올리기 바로 전에 남긴다. 올리는 사이에 앱이 꺼져도 이 글이 어느 쪽인지 잃지 않는다.
    /// 고친 제목은 변환 화면과 함께 쓴다
    pub fn press_publish(&mut self, d: &Draft, repo: &Repo, at_ms: u64) -> Result<(), String> {
        let mut info = self.paper_info()?;
        info.title = d.title.clone();
        self.save_paper_info(&info)?;
        let data = json!({ "repo": repo.home(), "id": d.id, "about": d.about, "stamp": d.stamp });
        self.store
            .append_event(at_ms, kind::PUBLISHED, &data.to_string())
            .map_err(err)?;
        Ok(())
    }
}

/// 이 글의 제목과, 발행을 누른 적이 있으면 마지막 것
pub struct Start {
    title: String,
    pressed: Option<Pressed>,
}

/// 글을 붙들지 않고 부른다: 올리는 중이면 끝날 때까지 기다린다
pub fn view(start: Start, set: &Publish, data: &Path) -> Result<PublishView, String> {
    let old = start.pressed;
    let mut v = PublishView {
        repo: set.repo.clone(),
        name: set.name.clone(),
        author: set.author.clone(),
        pick: Pick::of(set),
        site: None,
        posts: vec![],
        here: None,
        title: start.title,
        about: old.as_ref().map(|p| p.about.clone()).unwrap_or_default(),
    };
    if set.repo.is_empty() {
        return Ok(v);
    }
    let repo = Repo::parse(&set.repo)?;
    let _one = alone();
    let dir = folder(data, &repo);
    let site = Site::read(&dir)?.unwrap_or_default();
    let at = base(&repo, &dir);
    v.here = old.and_then(|p| site.post(&p.id).map(|p| p.id.clone()));
    v.posts = site.posts.iter().map(|p| shown(p, &at)).collect();
    v.site = Some(at);
    Ok(v)
}

/// 마지막에 올린 판의 주소와 도장
pub fn published_at(start: Start, set: &Publish, data: &Path) -> Result<(String, String), String> {
    let stamp = start.pressed.as_ref().map(|p| p.stamp.clone());
    let v = view(start, set, data)?;
    let post = v.posts.into_iter().find(|p| Some(&p.id) == v.here.as_ref());
    post.map(|p| p.url)
        .zip(stamp)
        .ok_or_else(|| "이 글은 아직 올리지 않았습니다".into())
}

fn shown(p: &Post, base: &str) -> PostView {
    PostView {
        id: p.id.clone(),
        title: p.title.clone(),
        date: p.date.clone(),
        updated: p.updated.clone(),
        url: format!("{base}{}/", p.slug),
    }
}

impl Work {
    pub fn run(self, now_ms: u64) -> Result<Draft, String> {
        let made = self.job.run()?;
        let mut v = made.view;
        let body = body_of(&v.source).to_string();
        let pictures: Files = made
            .files
            .into_iter()
            .filter(|(n, _)| n.starts_with("image-"))
            .collect();
        // 블로그에 붙여 넣을 때의 말이다. 여기서는 그림도 함께 올라간다
        v.before.retain(|b| !b.starts_with("붙여 넣을 때"));
        if yeobaek_library::redact::scrub(&v.plain).1 > 0 {
            v.before.insert(
                0,
                "키나 비밀번호처럼 보이는 글이 있습니다. 공개해도 되는지 보세요".into(),
            );
        }
        let mut h = blake3::Hasher::new();
        for s in [&self.title, &self.about, &body] {
            h.update(s.as_bytes()).update(&[0]);
        }
        for l in &self.record {
            h.update(l.value.as_bytes())
                .update(l.parts.join("\n").as_bytes());
        }
        for (_, bytes) in &pictures {
            h.update(bytes);
        }
        Ok(Draft {
            audit: v.audit,
            blanks: v.blanks,
            before: v.before,
            title: self.title,
            about: self.about,
            body,
            rich: v.rich,
            pictures,
            record: self.record,
            stamp: h.finalize().to_hex()[..16].to_string(),
            id: self.id.unwrap_or_else(|| format!("{now_ms:x}")),
        })
    }
}

impl Draft {
    fn page<'a>(&'a self, body: &'a str) -> Page<'a> {
        Page {
            body,
            record: &self.record,
            stamp: &self.stamp,
            pictures: &self.pictures,
        }
    }

    pub fn preview(self, set: &Publish, data: &Path, today: &str) -> PublishPreview {
        let old = Repo::parse(&set.repo).ok().and_then(|r| {
            let _one = alone();
            Site::read(&folder(data, &r)).ok()?
        });
        let mut site = old.unwrap_or_default();
        (site.name, site.author) = (set.name.clone(), set.author.clone());
        let post = site.put(&self.id, &self.title, &self.about, today);
        PublishPreview {
            page: site.page(&post, &self.page(&self.rich), None),
            audit: self.audit,
            blanks: self.blanks,
            before: self.before,
        }
    }

    /// 올려도 되나: 제목이 있고 문장이 하나도 달라지지 않았을 때만
    pub fn check(&self) -> Result<(), String> {
        if self.title.is_empty() {
            return Err("글 제목을 적어 주세요".into());
        }
        if self.audit.changed > 0 {
            return Err(format!(
                "문장이 {}곳 달라져 올리지 않았습니다",
                self.audit.changed
            ));
        }
        Ok(())
    }

    /// 저장소에 올린다. 달라진 것이 없으면 거짓
    pub fn publish(
        &self,
        set: &Publish,
        repo: &Repo,
        dir: &Path,
        today: &str,
    ) -> Result<bool, String> {
        self.check()?;
        change(set, repo, dir, |site, at| {
            let post = site.put(&self.id, &self.title, &self.about, today);
            site.write_post(dir, &post, &self.page(&self.body), at)?;
            Ok(Some((format!("발행 {}", post.slug), post.slug)))
        })
    }
}

/// 저장소와 맞추고, 고치고, 목록까지 다시 써서 올린다. 실패하면 사본을 되돌려 화면이 올라간 것으로 보지 않게 한다
fn change(
    set: &Publish,
    repo: &Repo,
    dir: &Path,
    edit: impl FnOnce(&mut Site, &str) -> Result<Option<(String, String)>, String>,
) -> Result<bool, String> {
    let _one = alone();
    let branch = mirror(repo, dir)?;
    let mut site = check_ours(dir)?.unwrap_or_else(|| Site::new("", ""));
    (site.name, site.author) = (set.name.clone(), set.author.clone());
    let at = base(repo, dir);
    let done = (|| {
        let (what, slug) = edit(&mut site, &at)?.unwrap_or(("이름 고침".into(), String::new()));
        let mut paths = site.write(dir)?;
        if !slug.is_empty() {
            paths.push(slug);
        }
        Ok(send(dir, &branch, &paths, &what)?)
    })();
    if done.is_err() {
        git::undo(dir);
    }
    done
}

/// 저장소에 닿는지, 쓸 수 있는 곳인지 보고 이름을 맞춘다. 전에 올린 글이 있을 때만 올린다
pub fn connect(set: &Publish, repo: &Repo, dir: &Path) -> Result<(), String> {
    let old = {
        let _one = alone();
        mirror(repo, dir)?;
        check_ours(dir)?
    };
    if old.is_some_and(|s| (s.name, s.author) != (set.name.clone(), set.author.clone())) {
        change(set, repo, dir, |_, _| Ok(None))?;
    }
    Ok(())
}

/// 글을 페이지에서 내린다. 저장소의 지난 기록에는 남는다
pub fn take_down(set: &Publish, repo: &Repo, dir: &Path, id: &str) -> Result<(), String> {
    change(set, repo, dir, |site, _| {
        let i = site
            .posts
            .iter()
            .position(|p| p.id == id)
            .ok_or("이미 내린 글입니다")?;
        let post = site.posts.remove(i);
        clear(dir, &post)?;
        Ok(Some((format!("내림 {}", post.slug), post.slug)))
    })
    .map(|_| ())
}

/// 브라우저로 열 주소. 화면은 주소를 보내지 않는다
pub fn address(set: &Publish, data: &Path, what: &str) -> Result<String, String> {
    if what == "new" {
        return Ok("https://github.com/new".into());
    }
    let repo = Repo::parse(&set.repo)?;
    let dir = folder(data, &repo);
    match what {
        "site" => Ok(base(&repo, &dir)),
        "pages" => Ok(format!("{}/settings/pages", repo.home())),
        id => {
            let site = Site::read(&dir)?.unwrap_or_default();
            let post = site.post(id).ok_or("이미 내린 글입니다")?;
            Ok(shown(post, &base(&repo, &dir)).url)
        }
    }
}

#[cfg(test)]
mod tests;
