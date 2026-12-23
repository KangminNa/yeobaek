//! 변환(11-4): 본문의 형식만 바꾼다. 블로그용 HTML과 마크다운.
//!
//! - 모델을 부르지 않고 네트워크로 나가는 것도 없다. 문장은 바꾸지 않는다. 바꾸는 것은 표시(`# `, `- `)와 출처 번호,
//!   흩어진 출처 목록(하나로 모음), 블록(표·그림·인용)이다.
//! - "문장 변경 0곳"은 만든 결과를 다시 읽어서 센다([`audit`]). 마크다운은 표준 해석기로 풀어서 읽는다. 원문의 모든 줄이
//!   차례대로 있고, 그 밖의 줄은 앱이 더했다고 밝힌 것(캡션, 표의 칸, 출처)뿐이어야 한다. 하나라도 어긋나면 저장하지 않는다.
//! - 도표는 화면이 그려 PNG로 준다(글꼴이 화면에 있다). 앱은 그림 꼴인지, 본문에 있는 도표 블록인지 본다.
//! - 저장은 글 폴더 `변환/<형식>/`에. 이미 있으면 번호를 붙여 새로 만들고 덮어쓰지 않는다.
//! - 블록 제목은 모델이 지은 글이라 넣지 않는다. 사용자가 쓴 캡션만 나간다. AI 그림 표시는 늘 붙는다.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::json;
use yeobaek_brain::block::{BlockData, BlockKind, picture_ext, picture_mime};
use yeobaek_core::doc::{self, Part, Span};
use yeobaek_core::text::sentences;
use yeobaek_store::kind;

use crate::session::Session;

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;
const REF_TITLE: &str = "참고 자료";
const STYLE: &str = "body{max-width:680px;margin:40px auto;padding:0 20px;font-family:system-ui,sans-serif;font-size:17px;line-height:1.8;color:#111}\
figure{margin:1.6em 0}img{max-width:100%;height:auto}table{border-collapse:collapse}th,td{padding:4px 12px;border-bottom:1px solid #ddd;text-align:left}\
figcaption,.source{color:#555;font-size:.85em}blockquote{margin:0;padding-left:14px;border-left:3px solid #111}li,p,td{overflow-wrap:anywhere}";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    Html,
    Markdown,
}

impl Format {
    fn folder(self) -> &'static str {
        match self {
            Self::Html => "블로그-HTML",
            Self::Markdown => "블로그-마크다운",
        }
    }
    fn file(self) -> &'static str {
        match self {
            Self::Html => "글.html",
            Self::Markdown => "글.md",
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct ConvertAsk {
    pub format: Format,
    pub title: String,
    /// 도표 블록 번호 → 화면이 그린 PNG(base64)
    #[serde(default)]
    pub charts: HashMap<i64, String>,
    #[serde(default)]
    pub save: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ConvertView {
    /// 미리보기(HTML 문서 하나. 스크립트 없음). 화면은 막아 둔 틀(sandbox)에 넣는다
    pub preview: String,
    /// 붙여 넣을 조각(제목 없음, 그림은 `data:`)
    pub rich: String,
    pub plain: String,
    /// 파일에 저장할 글(HTML 문서나 마크다운)
    pub source: String,
    pub audit: Audit,
    pub changes: Vec<String>,
    pub blanks: Vec<String>,
    pub before: Vec<String>,
    /// 저장했으면 폴더
    pub saved: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Audit {
    /// 본문 문장 수
    pub sentences: usize,
    /// 결과에서 달라졌거나 없어졌거나 까닭 없이 더해진 곳
    pub changed: usize,
    /// 어긋난 줄 몇 개
    pub examples: Vec<String>,
}

/// 변환할 블록 하나(기록에서 읽은 것)
#[derive(Debug, Clone, Default)]
pub struct BlockIn {
    pub kind: BlockKind,
    pub caption: String,
    pub data: Option<BlockData>,
    pub picture: Option<Vec<u8>>,
}

enum Out {
    Heading(usize, Vec<Inline>),
    Para(Vec<Vec<Inline>>),
    List(Vec<Vec<Inline>>),
    Figure(Figure),
    Refs(String, Vec<String>),
}

enum Inline {
    Text(String),
    Cite(Vec<usize>),
    Url(String),
}

#[derive(Default)]
struct Figure {
    picture: Option<usize>,
    alt: String,
    table: Option<(Vec<String>, Vec<Vec<String>>)>,
    quote: Option<String>,
    caption: Option<String>,
    source: Option<String>,
}

struct Pic {
    file: String,
    mime: &'static str,
    bytes: Vec<u8>,
}

struct Built {
    out: Vec<Out>,
    pictures: Vec<Pic>,
    changes: Vec<String>,
    blanks: Vec<String>,
    before: Vec<String>,
}

fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn short(s: &str) -> String {
    let s = squash(s);
    if s.chars().count() <= 40 {
        s
    } else {
        format!("{}…", s.chars().take(40).collect::<String>())
    }
}

fn is_web(s: &str) -> bool {
    s.starts_with("https://") || s.starts_with("http://")
}

/// 같은 출처인가를 가르는 열쇠: 주소가 있으면 주소, 없으면 글 전체
fn ref_key(text: &str) -> String {
    doc::spans(text)
        .into_iter()
        .rev()
        .find_map(|s| match s {
            Span::Url(u) => Some(u.trim_end_matches('/').to_string()),
            _ => None,
        })
        .unwrap_or_else(|| squash(text))
}

/// 흩어진 출처 목록과 번호를 하나로 잇는다. 번호는 본문에서 처음 부른 차례
struct Refs<'a> {
    lists: Vec<(usize, &'a [(usize, String)])>,
    order: Vec<(String, String)>,
    renumbered: usize,
    unknown: Vec<String>,
}

impl Refs<'_> {
    /// `at`번째 덩이에서 부른 `n`: 그 뒤 첫 목록(써줘가 글 끝에 목록을 붙인다), 없으면 바로 앞 목록
    fn find(&self, at: usize, n: usize) -> Option<&str> {
        let has = |l: &&(usize, &[(usize, String)])| l.1.iter().any(|(k, _)| *k == n);
        let next = self.lists.iter().filter(|l| l.0 > at).find(has);
        let list = next.or_else(|| self.lists.iter().rev().filter(|l| l.0 < at).find(has))?;
        list.1
            .iter()
            .find(|(k, _)| *k == n)
            .map(|(_, t)| t.as_str())
    }

    fn number(&mut self, text: &str) -> usize {
        let key = ref_key(text);
        if let Some(i) = self.order.iter().position(|(k, _)| *k == key) {
            return i + 1;
        }
        self.order.push((key, text.to_string()));
        self.order.len()
    }

    fn line(&mut self, at: usize, line: &str) -> Vec<Inline> {
        doc::spans(line)
            .into_iter()
            .map(|s| match s {
                Span::Text(t) => Inline::Text(t),
                Span::Url(u) => Inline::Url(u),
                Span::Cite(ns) => {
                    let found: Option<Vec<String>> = ns
                        .iter()
                        .map(|n| self.find(at, *n).map(String::from))
                        .collect();
                    let Some(found) = found else {
                        self.unknown.push(short(line));
                        // 맞는 출처가 없는 번호는 사용자가 적은 그대로 둔다
                        return Inline::Cite(ns);
                    };
                    let mut new: Vec<usize> = Vec::new();
                    for t in &found {
                        let n = self.number(t);
                        if !new.contains(&n) {
                            new.push(n);
                        }
                    }
                    self.renumbered += usize::from(new != ns);
                    Inline::Cite(new)
                }
            })
            .collect()
    }
}

fn build(text: &str, blocks: &HashMap<i64, BlockIn>) -> Built {
    let parts = doc::parse(text);
    let mut refs = Refs {
        lists: parts
            .iter()
            .enumerate()
            .filter_map(|(i, p)| match p {
                Part::Refs { items, .. } => Some((i, items.as_slice())),
                _ => None,
            })
            .collect(),
        order: vec![],
        renumbered: 0,
        unknown: vec![],
    };
    let mut b = Built {
        out: vec![],
        pictures: vec![],
        changes: vec![],
        blanks: vec![],
        before: vec![],
    };
    let (mut headings, mut lists, mut figures, mut tables, mut quotes) = (0, 0, 0, 0, 0);
    let mut own_sources = false;
    for (at, p) in parts.iter().enumerate() {
        match p {
            Part::Heading(level, t) => {
                headings += 1;
                b.out.push(Out::Heading(*level, refs.line(at, t)));
            }
            Part::Para(lines) => b
                .out
                .push(Out::Para(lines.iter().map(|l| refs.line(at, l)).collect())),
            Part::List(items) => {
                lists += 1;
                b.out
                    .push(Out::List(items.iter().map(|l| refs.line(at, l)).collect()));
            }
            Part::Refs { .. } => {}
            Part::Block(id) => {
                let Some(block) = blocks.get(id) else {
                    b.blanks
                        .push(format!("블록 {id}: 이 글에 없는 블록이라 뺐습니다"));
                    continue;
                };
                let Some(data) = &block.data else {
                    b.blanks.push(format!("블록 {id}: 아직 비어 있어 뺐습니다"));
                    continue;
                };
                let caption = squash(&block.caption);
                let mut f = Figure {
                    alt: caption.clone(),
                    ..Default::default()
                };
                let label = match block.kind {
                    BlockKind::Chart | BlockKind::Photo => {
                        let pic = block
                            .picture
                            .as_ref()
                            .and_then(|p| Some((p, picture_mime(p)?)));
                        let Some((bytes, mime)) = pic else {
                            b.blanks
                                .push(format!("블록 {id}: 그림을 만들지 못해 뺐습니다"));
                            continue;
                        };
                        figures += 1;
                        b.pictures.push(Pic {
                            file: format!("image-{}.{}", b.pictures.len() + 1, picture_ext(mime)),
                            mime,
                            bytes: bytes.clone(),
                        });
                        f.picture = Some(b.pictures.len() - 1);
                        format!("그림 {figures}")
                    }
                    BlockKind::Table => {
                        tables += 1;
                        f.table = Some((data.columns.clone(), data.rows.clone()));
                        format!("표 {tables}")
                    }
                    BlockKind::Quote => {
                        quotes += 1;
                        f.quote = data.quote.as_ref().map(|q| squash(&q.text));
                        String::new()
                    }
                };
                if caption.is_empty() && block.kind != BlockKind::Quote {
                    b.blanks
                        .push(format!("{label}(블록 {id}): 캡션이 비었습니다"));
                }
                f.caption = match (label.is_empty(), caption.is_empty()) {
                    (true, true) => None,
                    (true, false) => Some(caption),
                    (false, true) => Some(label),
                    (false, false) => Some(format!("{label}. {caption}")),
                };
                // 본문에서 만든 것은 출처가 이 글 자신이다. 서재 자료는 이름만 나간다(이 컴퓨터의 경로는 내보내지 않는다)
                let mut sources: Vec<String> = data
                    .sources
                    .iter()
                    .filter(|s| s.locator != "본문")
                    .map(|s| {
                        let title = squash(&s.title);
                        if !is_web(&s.locator) {
                            own_sources = true;
                            title
                        } else if title == s.locator || title.is_empty() {
                            s.locator.clone()
                        } else {
                            format!("{title}, {}", s.locator)
                        }
                    })
                    .collect();
                if let Some(img) = &data.image {
                    sources.push(format!("AI가 만든 그림 · {}", img.model));
                } else if !sources.is_empty() {
                    sources[0] = format!("출처: {}", sources[0]);
                }
                f.source = (!sources.is_empty()).then(|| sources.join("; "));
                b.out.push(Out::Figure(f));
            }
        }
    }
    let cited = refs.order.len();
    let mut title = None;
    for p in &parts {
        if let Part::Refs { title: t, items } = p {
            title = title.or(t.clone());
            for (_, text) in items {
                refs.number(text);
            }
        }
    }
    let count = |v: &mut Vec<String>, n: usize, s: String| {
        if n > 0 {
            v.push(s);
        }
    };
    count(
        &mut b.changes,
        headings,
        format!("\"# \"로 적은 제목 {headings}개를 소제목으로"),
    );
    count(
        &mut b.changes,
        lists,
        format!("\"- \"로 적은 목록 {lists}개를 목록으로"),
    );
    let made = [(figures, "그림"), (tables, "표"), (quotes, "인용")]
        .iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, k)| format!("{k} {n}개"))
        .collect::<Vec<_>>()
        .join(", ");
    count(
        &mut b.changes,
        made.len(),
        format!("블록을 {made}로(블록 제목은 빼고 캡션만)"),
    );
    let total: usize = refs.lists.iter().map(|l| l.1.len()).sum();
    count(
        &mut b.changes,
        refs.lists.len(),
        format!(
            "출처 목록 {}개({total}줄)를 글 끝의 하나({}줄)로",
            refs.lists.len(),
            refs.order.len()
        ),
    );
    count(
        &mut b.changes,
        refs.renumbered,
        format!("출처 번호 {}곳을 새 차례로", refs.renumbered),
    );
    for l in &refs.unknown {
        b.blanks.push(format!("번호에 맞는 출처가 없습니다: {l}"));
    }
    for l in text.lines() {
        for (at, mark) in l.match_indices("[확인 필요]") {
            // 앞말을 함께 보인다. 문장 끝 뒤에 붙는 일이 많아 문장만으로는 어디인지 알 수 없다
            let before: Vec<char> = l[..at].chars().rev().take(30).collect();
            let before: String = before.into_iter().rev().collect();
            b.blanks
                .push(format!("확인할 곳이 남아 있습니다: …{before}{mark}"));
        }
    }
    if refs.lists.len() > 1 {
        b.before
            .push("출처 목록이 여럿이라 번호를 이었습니다. 번호마다 맞는 자료인지 보세요".into());
    }
    let uncited = refs.order.len() - cited;
    count(
        &mut b.before,
        uncited,
        format!("본문에서 부르지 않은 출처가 {uncited}개 있습니다"),
    );
    if own_sources {
        b.before
            .push("서재 자료의 이름이 블록 출처로 나갑니다. 공개해도 되는 이름인지 보세요".into());
    }
    if !b.pictures.is_empty() {
        b.before.push(
            "붙여 넣을 때 그림을 받지 않는 블로그가 있습니다. 빠졌으면 저장한 폴더의 그림을 올리세요".into(),
        );
    }
    if quotes > 0 {
        b.before.push("인용한 구절의 이용 조건을 확인하세요".into());
    }
    if !refs.order.is_empty() {
        let items = refs.order.into_iter().map(|(_, t)| squash(&t)).collect();
        b.out
            .push(Out::Refs(title.unwrap_or_else(|| REF_TITLE.into()), items));
    }
    b
}

// ── HTML ────────────────────────────────────────────

fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// 글자 속 주소를 고리로. 주소는 http(s)만([`doc::spans`])
fn linked(s: &str) -> String {
    doc::spans(s)
        .into_iter()
        .map(|x| match x {
            Span::Url(u) => link(&u),
            Span::Text(t) => esc(&t),
            Span::Cite(n) => esc(&cite_text(&n)),
        })
        .collect()
}

fn link(u: &str) -> String {
    format!("<a href=\"{0}\">{0}</a>", esc(u))
}

fn cite_text(ns: &[usize]) -> String {
    let ns: Vec<String> = ns.iter().map(usize::to_string).collect();
    format!("[{}]", ns.join(", "))
}

fn html_line(line: &[Inline]) -> String {
    line.iter()
        .map(|i| match i {
            Inline::Text(t) => esc(t),
            Inline::Url(u) => link(u),
            Inline::Cite(n) => cite_text(n),
        })
        .collect()
}

fn html(out: &[Out], src: impl Fn(usize) -> String) -> String {
    let mut h = String::new();
    for o in out {
        match o {
            Out::Heading(level, t) => {
                let n = level + 1;
                h.push_str(&format!("<h{n}>{}</h{n}>\n", html_line(t)));
            }
            Out::Para(lines) => {
                let lines: Vec<String> = lines.iter().map(|l| html_line(l)).collect();
                h.push_str(&format!("<p>{}</p>\n", lines.join("<br>\n")));
            }
            Out::List(items) => {
                h.push_str("<ul>\n");
                for i in items {
                    h.push_str(&format!("<li>{}</li>\n", html_line(i)));
                }
                h.push_str("</ul>\n");
            }
            Out::Figure(f) => {
                h.push_str("<figure>\n");
                if let Some(p) = f.picture {
                    h.push_str(&format!(
                        "<img src=\"{}\" alt=\"{}\">\n",
                        esc(&src(p)),
                        esc(&f.alt)
                    ));
                }
                if let Some((cols, rows)) = &f.table {
                    let row = |tag: &str, cells: &[String]| {
                        let cells: String = cells
                            .iter()
                            .map(|c| format!("<{tag}>{}</{tag}>", esc(&squash(c))))
                            .collect();
                        format!("<tr>{cells}</tr>\n")
                    };
                    h.push_str(&format!(
                        "<table>\n<thead>\n{}</thead>\n<tbody>\n",
                        row("th", cols)
                    ));
                    for r in rows {
                        h.push_str(&row("td", r));
                    }
                    h.push_str("</tbody>\n</table>\n");
                }
                if let Some(q) = &f.quote {
                    h.push_str(&format!("<blockquote><p>{}</p></blockquote>\n", esc(q)));
                }
                if let Some(c) = &f.caption {
                    h.push_str(&format!("<figcaption>{}</figcaption>\n", esc(c)));
                }
                if let Some(s) = &f.source {
                    h.push_str(&format!("<p class=\"source\">{}</p>\n", linked(s)));
                }
                h.push_str("</figure>\n");
            }
            Out::Refs(title, items) => {
                h.push_str(&format!("<h2>{}</h2>\n<ol>\n", esc(title)));
                for i in items {
                    h.push_str(&format!("<li>{}</li>\n", linked(i)));
                }
                h.push_str("</ol>\n");
            }
        }
    }
    h
}

fn page(title: &str, body: &str) -> String {
    let t = esc(title);
    let h1 = if t.is_empty() {
        String::new()
    } else {
        format!("<h1>{t}</h1>\n")
    };
    format!(
        "<!DOCTYPE html>\n<html lang=\"ko\">\n<head>\n<meta charset=\"utf-8\">\n<title>{t}</title>\n<style>{STYLE}</style>\n</head>\n<body>\n{h1}{body}</body>\n</html>\n"
    )
}

// ── 마크다운 ─────────────────────────────────────────

/// 글자 그대로 보이게 표시 글자를 막는다. `first`면 줄 머리에서만 뜻이 있는 것도
fn md(s: &str, first: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if "\\`*_[]<>|~&$".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    if first {
        let digits = out.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0 && out[digits..].starts_with(['.', ')']) {
            out.insert(digits, '\\');
        } else if out.starts_with(['#', '+', '-', '=', ':']) {
            out.insert(0, '\\');
        }
    }
    out
}

fn md_line(line: &[Inline]) -> String {
    let mut out = String::new();
    for i in line {
        match i {
            Inline::Text(t) => out.push_str(&md(t, out.is_empty())),
            Inline::Url(u) => out.push_str(&format!("<{u}>")),
            Inline::Cite(n) => out.push_str(&md(&cite_text(n), false)),
        }
    }
    out
}

fn md_linked(s: &str, first: bool) -> String {
    let mut out = String::new();
    for x in doc::spans(s) {
        match x {
            Span::Url(u) => out.push_str(&format!("<{u}>")),
            Span::Text(t) => out.push_str(&md(&t, first && out.is_empty())),
            Span::Cite(n) => out.push_str(&md(&cite_text(&n), false)),
        }
    }
    out
}

fn markdown(title: &str, out: &[Out], src: impl Fn(usize) -> String) -> String {
    let mut m: Vec<String> = Vec::new();
    if !title.is_empty() {
        m.push(format!("# {}", md(title, false)));
    }
    for o in out {
        match o {
            Out::Heading(level, t) => {
                // 제목 끝의 #은 표시로 읽혀 사라진다
                let t = md_line(t);
                let t = match t.trim_end_matches('#') {
                    kept if kept.len() < t.len() => {
                        format!("{kept}{}", "\\#".repeat(t.len() - kept.len()))
                    }
                    _ => t,
                };
                m.push(format!("{} {t}", "#".repeat(level + 1)));
            }
            Out::Para(lines) => m.push(
                lines
                    .iter()
                    .map(|l| md_line(l))
                    .collect::<Vec<_>>()
                    .join("  \n"),
            ),
            Out::List(items) => m.push(
                items
                    .iter()
                    .map(|i| format!("- {}", md_line(i)))
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            Out::Figure(f) => {
                if let Some(p) = f.picture {
                    m.push(format!("![{}]({})", md(&f.alt, false), src(p)));
                }
                if let Some((cols, rows)) = &f.table {
                    let row = |r: &[String]| {
                        let cells: Vec<String> = r.iter().map(|c| md(&squash(c), false)).collect();
                        format!("| {} |", cells.join(" | "))
                    };
                    let mut t = vec![row(cols), format!("|{}", " --- |".repeat(cols.len()))];
                    t.extend(rows.iter().map(|r| row(r)));
                    m.push(t.join("\n"));
                }
                if let Some(q) = &f.quote {
                    m.push(format!("> {}", md(q, true)));
                }
                if let Some(c) = &f.caption {
                    m.push(md(c, true));
                }
                if let Some(s) = &f.source {
                    m.push(md_linked(s, true));
                }
            }
            Out::Refs(title, items) => {
                m.push(format!("## {}", md(title, false)));
                m.push(
                    items
                        .iter()
                        .enumerate()
                        .map(|(i, t)| format!("{}. {}", i + 1, md_linked(t, true)))
                        .collect::<Vec<_>>()
                        .join("\n"),
                );
            }
        }
    }
    m.join("\n\n") + "\n"
}

/// 마크다운을 표준(CommonMark와 표) 해석기로 푼다. 미리보기와 확인에 쓴다
fn md_to_html(source: &str) -> String {
    use pulldown_cmark::{Options, Parser, html};
    let mut out = String::new();
    html::push_html(
        &mut out,
        Parser::new_ext(
            source,
            Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH,
        ),
    );
    out
}

// ── 확인 ────────────────────────────────────────────

/// HTML을 보이는 글의 줄로. 만든 코드와 따로, 태그를 떼고 글자를 푼다
fn visible_lines(html: &str) -> Vec<String> {
    const INLINE: &[&str] = &["a", "em", "strong", "code", "del"];
    let body = html
        .split_once("<body>")
        .map_or(html, |(_, b)| b.trim_end());
    let mut text = String::new();
    let mut rest = body;
    while let Some(open) = rest.find('<') {
        text.push_str(&rest[..open].replace('\n', " "));
        let Some(close) = rest[open..].find('>') else {
            break;
        };
        let name = rest[open + 1..open + close]
            .trim_start_matches('/')
            .split([' ', '/'])
            .next()
            .unwrap_or("");
        if !INLINE.contains(&name) {
            text.push('\n');
        }
        rest = &rest[open + close + 1..];
    }
    text.push_str(&rest.replace('\n', " "));
    text.lines()
        .map(|l| {
            let l = l
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&quot;", "\"")
                .replace("&#39;", "'")
                .replace("&amp;", "&");
            squash(&l)
        })
        .filter(|l| !l.is_empty())
        .collect()
}

/// 바뀌어도 되는 출처 번호를 지운다. 같은 자료의 번호가 하나로 합쳐질 수 있어 개수도 보지 않는다
fn without_numbers(line: &str) -> String {
    let s: String = doc::spans(line)
        .into_iter()
        .map(|s| match s {
            Span::Text(t) => t,
            Span::Url(u) => u,
            Span::Cite(_) => "[#]".into(),
        })
        .collect();
    squash(&s)
}

/// 원문에서 결과에 그대로 있어야 할 줄. 구조로 읽은 것([`doc::parse`])과 따로 원문 줄에서 바로 뽑는다:
/// 자리 줄과, 출처로 나간 줄만 뺀다
fn own_lines(text: &str, parts: &[Part]) -> Vec<String> {
    let mut listed: Vec<String> = Vec::new();
    for p in parts {
        if let Part::Refs { title, items } = p {
            listed.extend(title.clone());
            listed.extend(items.iter().map(|(n, t)| format!("[{n}] {t}")));
        }
    }
    let mut listed = listed.into_iter().map(|l| squash(&l)).peekable();
    text.lines()
        .filter(|l| !l.trim().is_empty() && doc::marker_id(l.trim_end()).is_none())
        .filter_map(|l| {
            let bare = doc::heading(l.trim_end())
                .map(|(_, t)| t)
                .or_else(|| doc::list_item(l.trim_end()))
                .unwrap_or(l);
            let bare = squash(bare);
            if listed.next_if(|x| *x == bare).is_some() {
                return None;
            }
            Some(bare)
        })
        .collect()
}

/// 앱이 더했다고 밝히는 줄(차례대로)
fn added_lines(title: &str, out: &[Out]) -> Vec<String> {
    let mut v = vec![title.to_string()];
    for o in out {
        match o {
            Out::Figure(f) => {
                if let Some((cols, rows)) = &f.table {
                    v.extend(cols.iter().cloned());
                    v.extend(rows.iter().flatten().cloned());
                }
                v.extend(f.quote.clone());
                v.extend(f.caption.clone());
                v.extend(f.source.clone());
            }
            Out::Refs(t, items) => {
                v.push(t.clone());
                v.extend(items.iter().cloned());
            }
            _ => {}
        }
    }
    v.iter()
        .map(|s| without_numbers(&squash(s)))
        .filter(|s| !s.is_empty())
        .collect()
}

/// 결과를 다시 읽어 원문과 한 줄씩 견준다
fn audit(own: &[String], added: &[String], result: &str) -> Audit {
    let count = |l: &str| sentences(l).len().max(1);
    let mut a = Audit {
        sentences: own.iter().map(|l| count(l)).sum(),
        ..Default::default()
    };
    let mut wrong = |line: &str, n: usize| {
        a.changed += n;
        if a.examples.len() < 5 {
            a.examples.push(short(line));
        }
    };
    let own: Vec<String> = own.iter().map(|l| without_numbers(l)).collect();
    let (mut i, mut k) = (0, 0);
    for line in visible_lines(result) {
        let line = without_numbers(&line);
        if own.get(i) == Some(&line) {
            i += 1;
        } else if added.get(k) == Some(&line) {
            k += 1;
        } else if let Some(skip) = own[i..].iter().position(|o| *o == line) {
            // 원문의 줄이 빠졌다
            for lost in &own[i..i + skip] {
                wrong(lost, count(lost));
            }
            i += skip + 1;
        } else {
            wrong(&line, 1);
        }
    }
    for lost in &own[i..] {
        wrong(lost, count(lost));
    }
    for lost in &added[k..] {
        wrong(lost, 1);
    }
    a
}

/// 변환. 파일은 쓰지 않는다. 저장할 그림을 함께 돌려준다
fn convert(
    text: &str,
    title: &str,
    format: Format,
    blocks: &HashMap<i64, BlockIn>,
) -> (ConvertView, Vec<(String, Vec<u8>)>) {
    let title = squash(title);
    let mut b = build(text, blocks);
    if title.is_empty() {
        b.blanks.insert(0, "글 제목이 비었습니다".into());
    }
    let file = |i: usize| b.pictures[i].file.clone();
    let inline = |i: usize| {
        let p = &b.pictures[i];
        format!("data:{};base64,{}", p.mime, B64.encode(&p.bytes))
    };
    let own = own_lines(text, &doc::parse(text));
    let added = added_lines(&title, &b.out);
    let (source, rich, preview, checked) = match format {
        Format::Html => {
            let source = page(&title, &html(&b.out, file));
            let rich = html(&b.out, inline);
            let preview = page(&title, &rich);
            (source.clone(), rich, preview, source)
        }
        Format::Markdown => {
            let source = markdown(&title, &b.out, file);
            let checked = md_to_html(&source);
            // 미리보기는 저장할 마크다운을 푼 것에 그림만 끼운다
            let mut shown = checked.clone();
            for (i, p) in b.pictures.iter().enumerate() {
                shown = shown.replace(
                    &format!("<img src=\"{}\"", p.file),
                    &format!("<img src=\"{}\"", inline(i)),
                );
            }
            (source, String::new(), page("", &shown), checked)
        }
    };
    let view = ConvertView {
        audit: audit(&own, &added, &checked),
        plain: match format {
            Format::Html => visible_lines(&rich).join("\n\n"),
            Format::Markdown => source.clone(),
        },
        preview,
        rich,
        source,
        changes: b.changes,
        blanks: b.blanks,
        before: b.before,
        saved: None,
    };
    let files = b.pictures.into_iter().map(|p| (p.file, p.bytes)).collect();
    (view, files)
}

/// 겹치지 않는 새 폴더: `블로그-HTML`, `블로그-HTML-2` …
fn new_folder(parent: &Path, name: &str) -> Result<PathBuf, String> {
    let fail = |e: std::io::Error| format!("저장하지 못했습니다: {e}");
    std::fs::create_dir_all(parent).map_err(fail)?;
    for n in 1..1000 {
        let dir = parent.join(if n == 1 {
            name.to_string()
        } else {
            format!("{name}-{n}")
        });
        match std::fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(fail(e)),
        }
    }
    Err("변환 폴더가 너무 많습니다. 오래된 것을 지워 주세요".into())
}

impl Session {
    /// 처음 제목: 서재의 글이면 폴더 이름, 아니면 파일 이름
    pub fn default_title(&self) -> String {
        let path = self.path();
        let name = |p: &Path, whole: bool| {
            let n = if whole { p.file_name() } else { p.file_stem() };
            n.and_then(|s| s.to_str()).unwrap_or("").to_string()
        };
        match name(path, false) {
            s if s == "본문" => path.parent().map(|p| name(p, true)).unwrap_or_default(),
            s => s,
        }
    }

    pub fn convert(&mut self, ask: &ConvertAsk, at_ms: u64) -> Result<ConvertView, String> {
        if self.is_out_of_sync() {
            return Err("본문을 다시 맞추는 중입니다. 잠시 뒤에 해 주세요".into());
        }
        let text = self.tracker.doc().to_string();
        let mut blocks = HashMap::new();
        for id in text.lines().filter_map(|l| doc::marker_id(l.trim_end())) {
            // 없는 블록은 채울 빈칸으로 알린다
            let Ok(v) = self.block_view(id) else { continue };
            let encoded = match v.kind {
                BlockKind::Chart => ask.charts.get(&id).map(String::as_str),
                _ => v
                    .image
                    .as_deref()
                    .and_then(|u| u.split_once(";base64,"))
                    .map(|x| x.1),
            };
            let picture = encoded.and_then(|e| B64.decode(e).ok());
            blocks.insert(
                id,
                BlockIn {
                    kind: v.kind,
                    caption: v.caption,
                    data: v.data,
                    picture,
                },
            );
        }
        let (mut view, files) = convert(&text, &ask.title, ask.format, &blocks);
        if !ask.save {
            return Ok(view);
        }
        if view.audit.changed > 0 {
            return Err(format!(
                "문장이 {}곳 달라져 저장하지 않았습니다",
                view.audit.changed
            ));
        }
        let parent = match self.blocks_dir().strip_prefix(self.folder().join("블록")) {
            Ok(own) => self.folder().join("변환").join(own),
            Err(_) => self.folder().join("변환"),
        };
        let dir = new_folder(&parent, ask.format.folder())?;
        let write = |name: &str, bytes: &[u8]| {
            std::fs::write(dir.join(name), bytes)
                .map_err(|e| format!("저장하지 못했습니다 ({name}): {e}"))
        };
        for (name, bytes) in &files {
            write(name, bytes)?;
        }
        write(ask.format.file(), view.source.as_bytes())?;
        let data = json!({
            "format": ask.format,
            "sentences": view.audit.sentences,
            "changed": 0,
            "folder": dir.file_name().and_then(|n| n.to_str()),
        });
        self.store
            .append_event(at_ms, kind::CONVERTED, &data.to_string())
            .map_err(|e| format!("기록하지 못했습니다: {e}"))?;
        view.saved = Some(dir.display().to_string());
        Ok(view)
    }

    fn folder(&self) -> PathBuf {
        self.path().parent().unwrap_or(Path::new(".")).to_path_buf()
    }
}

#[cfg(test)]
mod tests {
    use yeobaek_brain::block::{BlockSource, Image, Quote};

    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nrest";

    fn blocks() -> HashMap<i64, BlockIn> {
        let source = |title: &str, locator: &str| BlockSource {
            title: title.into(),
            locator: locator.into(),
        };
        let row = |a: &str, b: &str| vec![a.to_string(), b.to_string()];
        HashMap::from([
            (
                1,
                BlockIn {
                    kind: BlockKind::Table,
                    caption: "그늘과 햇볕의 기온".into(),
                    data: Some(BlockData {
                        kind: BlockKind::Table,
                        title: "모델이 지은 제목".into(),
                        columns: row("곳", "기온 | °C"),
                        rows: vec![row("그늘", "27.1"), row("<b>햇볕</b>", "29.4")],
                        sources: vec![source("기온 조사", "https://t.example/a_b?x=1&y=2")],
                        ..Default::default()
                    }),
                    picture: None,
                },
            ),
            (
                2,
                BlockIn {
                    kind: BlockKind::Photo,
                    caption: String::new(),
                    data: Some(BlockData {
                        kind: BlockKind::Photo,
                        image: Some(Image {
                            model: "openai/그림".into(),
                            ..Default::default()
                        }),
                        ..Default::default()
                    }),
                    picture: Some(PNG.to_vec()),
                },
            ),
            (
                3,
                BlockIn {
                    kind: BlockKind::Quote,
                    data: Some(BlockData {
                        kind: BlockKind::Quote,
                        quote: Some(Quote {
                            text: "나무는 도시의 에어컨이다.".into(),
                            source: 1,
                        }),
                        sources: vec![source("조경 자료.pdf", "자료/비밀 폴더/조경 자료.pdf#3")],
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            ),
            (4, BlockIn::default()),
        ])
    }

    /// 표시로 읽히기 쉬운 글자를 일부러 섞은 글
    const BODY: &str = "# 여름 #1 #\n\n우리 동네 느티나무가 베였다. *별표*와 _밑줄_, `코드`, <script>alert(1)</script> & 그리고 A&amp;B.\n\
        1. 이 줄은 번호로 시작한다.\n+ 더하기로 시작한다. ~~취소~~ $x$ | 막대\n\n\
        그늘은 시원하다[1]. 비용도 적다[2][1]. [확인 필요] 자세히는 https://a.example/x_y를 보라.\n\n\
        [1] 그늘 연구, https://ref.example/shade\n[2] 비용 연구, https://ref.example/cost\n\n\
        [[블록 1]]\n- 첫째 *항목*\n- 둘째\n[[블록 2]]\n\n\
        둘째 글이다[1]. 첫 연구를 다시 부른다[2, 3]. 없는 번호[9].\n    들여 쓴   줄이다. 이모지 🌳와 'quote' \"q\".\n---\n===\n\n\
        ## 출처\n\n[1] 새 연구, https://ref.example/new\n[2] 그늘 연구, https://ref.example/shade/\n[3] 안 겹치는 책\n\n\
        [[블록 3]]\n[[블록 4]]\n[[블록 77]]";

    #[test]
    fn both_formats_keep_every_sentence() {
        for format in [Format::Html, Format::Markdown] {
            let (v, files) = convert(BODY, "제목 *하나* <둘>", format, &blocks());
            assert_eq!(
                v.audit.changed, 0,
                "{format:?} {:?}\n{}",
                v.audit.examples, v.source
            );
            assert!(v.audit.sentences >= 15);
            assert_eq!(files, [("image-1.png".to_string(), PNG.to_vec())]);
            assert!(!v.preview.contains("<script"), "글은 태그가 되지 않는다");
            assert!(v.preview.contains("data:image/png;base64,"));
            assert!(!v.source.contains("data:"));
            for (no, why) in [
                ("비밀 폴더", "이 컴퓨터의 경로"),
                ("모델이 지은 제목", "블록 제목"),
            ] {
                assert!(!v.source.contains(no), "{why}");
            }
            assert!(v.source.contains("AI가 만든 그림 · openai/그림"));
        }
    }

    #[test]
    fn scattered_lists_become_one_numbered_by_first_use() {
        let (v, _) = convert(BODY, "제목", Format::Html, &blocks());
        let s = &v.source;
        assert!(s.contains("시원하다[1]. 비용도 적다[2][1]."), "{s}");
        // 둘째 글: 새 연구는 3, 그늘 연구는 이미 1, 책은 4. 없는 번호는 그대로
        assert!(s.contains("둘째 글이다[3]. 첫 연구를 다시 부른다[1, 4]. 없는 번호[9]."));
        let refs = s.split("<h2>출처</h2>").nth(1).expect("사용자가 적은 제목");
        let at = |t: &str| refs.find(t).unwrap_or_else(|| panic!("{t}: {refs}"));
        assert!(at("그늘 연구") < at("비용 연구") && at("비용 연구") < at("새 연구"));
        assert_eq!(refs.matches("<li>").count(), 4);
        let all = |v: &[String]| v.join("\n");
        assert!(all(&v.changes).contains("출처 목록 2개(5줄)를 글 끝의 하나(4줄)로"));
        assert!(all(&v.changes).contains("출처 번호 2곳"));
        let blanks = all(&v.blanks);
        for t in [
            "그림 1(블록 2): 캡션",
            "블록 4: 아직 비어",
            "블록 77: 이 글에 없는",
            "맞는 출처가 없습니다: 둘째 글이다",
            "비용도 적다[2][1]. [확인 필요]",
        ] {
            assert!(blanks.contains(t), "{t}\n{blanks}");
        }
    }

    /// 표시 글자를 마구 섞어도 글자 그대로 나간다
    #[test]
    fn random_markup_stays_literal() {
        const BITS: &[&str] = &[
            "*",
            "**",
            "_",
            "`",
            "``",
            "#",
            "# ",
            "- ",
            "+ ",
            "1. ",
            "2) ",
            ">",
            "<b>",
            "</p>",
            "<!--",
            "-->",
            "&amp;",
            "&",
            "[",
            "]",
            "(",
            ")",
            "![",
            "](x)",
            "[1]",
            "[^1]",
            "[x]",
            "|",
            "---",
            "===",
            "~",
            "~~~",
            ":",
            "\\",
            "\\*",
            "$",
            "!",
            "^",
            "\"",
            "'",
            "http://a.kr/_x_*",
            "https://b.kr/(q)?a=1&b=2",
            "www.c.kr",
            "a@b.kr",
            "한글",
            "나무",
            "말이다.",
            " ",
            "  ",
            "    ",
            "\t",
            "\n",
            "\n",
            "\n\n",
            "x",
            "0",
            "\u{a0}",
            "🌳",
            "&#42;",
            "\\n",
        ];
        let mut seed = 7u64;
        let mut next = |n: usize| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        for _ in 0..4000 {
            let text: String = (0..next(24) + 1).map(|_| BITS[next(BITS.len())]).collect();
            for format in [Format::Html, Format::Markdown] {
                let (v, _) = convert(&text, "제목", format, &HashMap::new());
                assert_eq!(
                    v.audit.changed, 0,
                    "{format:?}\n{text:?}\n{:?}\n{}",
                    v.audit.examples, v.source
                );
            }
        }
    }

    /// 확인이 정말로 잡는가: 결과를 일부러 망가뜨린다
    #[test]
    fn audit_catches_changes() {
        let text = "첫 문장이다. 둘째 문장이다.\n\n셋째 문단이다[1].\n\n넷째다.";
        let own = own_lines(text, &doc::parse(text));
        let good = html(&build(text, &HashMap::new()).out, |_| String::new());
        let run = |h: &str| audit(&own, &[], h);
        assert_eq!((run(&good).changed, run(&good).sentences), (0, 4));
        assert_eq!(run(&good.replace("[1]", "[7]")).changed, 0, "번호는 바뀐다");
        assert!(run(&good.replace("둘째", "두번째")).changed > 0);
        assert!(run(&good.replace("<p>넷째다.</p>", "")).changed > 0);
        assert!(run(&format!("{good}<p>덧붙인 말.</p>")).changed > 0);
        assert!(run(&good.replace("셋째 문단이다", "")).changed > 0);
        let swapped = good
            .replace("셋째", "X")
            .replace("넷째다", "셋째 문단이다[1]")
            .replace("X 문단이다[1]", "넷째다");
        assert!(run(&swapped).changed > 0, "차례도 본다");
    }

    #[test]
    fn saves_beside_the_doc_without_overwriting() {
        let dir = std::env::temp_dir().join(format!("yeobaek-convert-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let folder = dir.join("나무 이야기");
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("본문.txt");
        std::fs::write(&path, "첫 문장이다.\n").unwrap();
        let (mut s, _) = Session::open(&path).unwrap();
        assert_eq!(s.default_title(), "나무 이야기");
        let mut ask = ConvertAsk {
            format: Format::Markdown,
            title: s.default_title(),
            charts: HashMap::new(),
            save: false,
        };
        assert!(s.convert(&ask, 1).unwrap().saved.is_none());
        assert!(!folder.join("변환").exists(), "미리보기는 쓰지 않는다");
        ask.save = true;
        s.convert(&ask, 2).unwrap();
        let first = folder.join("변환/블로그-마크다운/글.md");
        std::fs::write(&first, "내가 고침").unwrap();
        s.convert(&ask, 3).unwrap();
        assert_eq!(std::fs::read_to_string(&first).unwrap(), "내가 고침");
        let second = std::fs::read_to_string(folder.join("변환/블로그-마크다운-2/글.md")).unwrap();
        assert_eq!(second, "# 나무 이야기\n\n첫 문장이다.\n");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "첫 문장이다.\n");

        // 다른 이름의 글은 제 폴더에
        let other = folder.join("둘째.txt");
        std::fs::write(&other, "다른 글.\n").unwrap();
        let (mut s, _) = Session::open(&other).unwrap();
        assert_eq!(s.default_title(), "둘째");
        s.convert(&ask, 4).unwrap();
        assert!(folder.join("변환/둘째/블로그-마크다운/글.md").is_file());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
