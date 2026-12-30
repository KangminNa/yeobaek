//! PDF로(11-5). 조판기(Typst)를 앱 안에서 돌린다. 네트워크도 다른 프로그램도 쓰지 않는다.
//!
//! - 글은 모두 문자열 값(`#"…"`)으로 넣는다. 조판기의 표시 문법으로 읽히는 글자가 없다.
//! - 글꼴은 앱에 든 것(나눔명조, 코드의 나눔고딕코딩, 학회 형식의 영문 글꼴). 없는 글자만 이 컴퓨터의 글꼴에서 찾고, 거기에도 없으면 알린다(빈 네모로 나오므로).

use std::collections::BTreeSet;
use std::sync::LazyLock;

use typst::diag::{FileError, FileResult};
use typst::foundations::{Bytes, Datetime, Duration, Smart};
use typst::layout::{Frame, FrameItem};
use typst::model::Destination;
use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt, World};
use typst_kit::fonts::FontStore;
use typst_layout::PagedDocument;

use unicode_normalization::UnicodeNormalization;

use super::html::cite_text;
use super::{Figure, Inline, Out, Pic};
use yeobaek_core::doc::{self, Span};
use yeobaek_core::text::one_line;

/// 미리보기로 그리는 쪽 수의 끝
pub const SHOWN: usize = 20;
/// 미리보기의 크기(포인트마다 점)
const SCALE: f64 = 1.5;

const PLAIN: &str = "#set page(paper: \"a4\", margin: 25mm, numbering: \"1\")
#set text(font: \"NanumMyeongjo\", size: 11pt, lang: \"ko\", hyphenate: false)
#set par(justify: true, leading: 0.9em, spacing: 1.4em)
#set list(marker: [•], indent: 0.5em, spacing: 0.9em)
#show heading: set text(hyphenate: false)
#show heading: set par(justify: false)
#show heading: set block(above: 1.8em, below: 1em)
#show heading.where(level: 1): set text(size: 14pt)
#show heading.where(level: 2): set text(size: 12.5pt)
#show heading.where(level: 3): set text(size: 11pt)
";

/// 형식마다 다른 모양
pub struct Look {
    pub set: String,
    /// 본문 앞(제목, 저자, 요약). 비었으면 제목만
    pub front: String,
    /// 본문 한 단의 폭(mm)
    pub width: f64,
    pub caption: &'static str,
    pub source: &'static str,
    pub refs: &'static str,
    /// 코드의 글씨 크기(pt)
    pub code: f64,
    pub bold_caption: bool,
    /// 표와 그림을 단 가운데에
    pub centered: bool,
    /// 그림의 캡션은 왼쪽에(IEEE)
    pub left_figure_caption: bool,
    /// `[1, 4]`를 `[1], [4]`로(IEEE)
    pub split_cites: bool,
    /// 쪽 번호가 있는가
    pub numbered: bool,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            set: PLAIN.into(),
            front: String::new(),
            width: 160.0,
            caption: "9.5pt",
            source: "8.5pt",
            refs: "11pt",
            code: 9.0,
            bold_caption: false,
            centered: false,
            left_figure_caption: false,
            split_cites: false,
            numbered: true,
        }
    }
}

static FONTS: LazyLock<FontStore> = LazyLock::new(|| {
    let mut fonts = FontStore::new();
    for data in [
        include_bytes!("../../fonts/NanumMyeongjo-Regular.ttf").as_slice(),
        include_bytes!("../../fonts/NanumMyeongjo-Bold.ttf").as_slice(),
        include_bytes!("../../fonts/NanumGothicCoding-Regular.ttf").as_slice(),
        include_bytes!("../../fonts/texgyretermes-regular.otf").as_slice(),
        include_bytes!("../../fonts/texgyretermes-bold.otf").as_slice(),
        include_bytes!("../../fonts/texgyretermes-italic.otf").as_slice(),
        include_bytes!("../../fonts/texgyretermes-bolditalic.otf").as_slice(),
        include_bytes!("../../fonts/LinLibertine_R.otf").as_slice(),
        include_bytes!("../../fonts/LinLibertine_RB.otf").as_slice(),
        include_bytes!("../../fonts/LinLibertine_RI.otf").as_slice(),
        include_bytes!("../../fonts/LinBiolinum_RB.otf").as_slice(),
    ] {
        fonts.extend(Font::iter(Bytes::new(data)).map(|f| {
            let info = f.info().clone();
            (f, info)
        }));
    }
    fonts.extend(typst_kit::fonts::system());
    fonts
});
static LIBRARY: LazyLock<LazyHash<Library>> = LazyLock::new(|| LazyHash::new(Library::default()));

fn id(name: &str) -> FileId {
    RootedPath::new(
        VirtualRoot::Project,
        VirtualPath::new(name).expect("앱이 지은 이름"),
    )
    .intern()
}

/// 조판기가 보는 세상: 글 하나와 그림들뿐이다. 이 컴퓨터의 파일은 보이지 않는다
struct Desk {
    main: Source,
    files: Vec<(FileId, Bytes)>,
}

impl World for Desk {
    fn library(&self) -> &LazyHash<Library> {
        &LIBRARY
    }
    fn book(&self) -> &LazyHash<FontBook> {
        FONTS.book()
    }
    fn main(&self) -> FileId {
        self.main.id()
    }
    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.main.id() {
            Ok(self.main.clone())
        } else {
            Err(FileError::AccessDenied)
        }
    }
    fn file(&self, id: FileId) -> FileResult<Bytes> {
        self.files
            .iter()
            .find(|(f, _)| *f == id)
            .map(|(_, b)| b.clone())
            .ok_or(FileError::AccessDenied)
    }
    fn font(&self, index: usize) -> Option<Font> {
        FONTS.font(index)
    }
    fn today(&self, _: Option<Duration>) -> Option<Datetime> {
        None
    }
}

pub struct Paper {
    pub pdf: Vec<u8>,
    /// 쪽마다의 PNG(많아야 [`SHOWN`])
    pub shown: Vec<Vec<u8>>,
    pub pages: usize,
    /// 어느 글꼴에도 없는 글자
    pub missing: Vec<String>,
    /// 걸린 주소
    pub links: Vec<String>,
}

fn fail(why: &str) -> String {
    format!("PDF를 만들지 못했습니다: {why}")
}

fn why(e: &typst::ecow::EcoVec<typst::diag::SourceDiagnostic>) -> String {
    fail(e.first().map_or("알 수 없음", |d| d.message.as_str()))
}

fn lay(title: &str, out: &[Out], pics: &[Pic], look: &Look) -> Result<PagedDocument, String> {
    let desk = Desk {
        main: Source::new(id("main.typ"), source(title, out, pics, look)),
        files: pics
            .iter()
            .map(|p| (id(&p.file), Bytes::new(p.bytes.clone())))
            .collect(),
    };
    let made = typst::compile::<PagedDocument>(&desk).output;
    // 앞서 조판한 것을 조금만 기억한다(제목만 고칠 때 빠르게)
    typst::comemo::evict(3);
    made.map_err(|e| why(&e))
}

pub fn render(title: &str, out: &[Out], pics: &[Pic], look: &Look) -> Result<Paper, String> {
    let made = lay(title, out, pics, look)?;
    let options = typst_pdf::PdfOptions {
        creator: Smart::Custom(Some("여백".into())),
        ..Default::default()
    };
    let pdf = typst_pdf::pdf(&made, &options).map_err(|e| why(&e))?;
    let shot = typst_render::RenderOptions {
        pixel_per_pt: SCALE.into(),
        ..Default::default()
    };
    let (mut missing, mut links) = (BTreeSet::new(), Vec::new());
    for p in made.pages() {
        tofu(&p.frame, &mut missing, &mut links);
    }
    let shown = made
        .pages()
        .iter()
        .take(SHOWN)
        .map(|p| quick_png(&typst_render::render(p, &shot)).map_err(|e| fail(&e.to_string())))
        .collect::<Result<_, _>>()?;
    Ok(Paper {
        pdf,
        shown,
        pages: made.pages().len(),
        missing: missing.into_iter().collect(),
        links,
    })
}

/// 미리보기용 PNG. 작게보다 빠르게 누른다(기본 방식은 쪽마다 0.5초)
fn quick_png(page: &tiny_skia::Pixmap) -> image::ImageResult<Vec<u8>> {
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    // 종이가 불투명한 흰색이라 투명도는 버려도 같다
    let rgb: Vec<u8> = page
        .data()
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[0], p[1], p[2]])
        .collect();
    let mut out = Vec::new();
    image::ImageEncoder::write_image(
        PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::Up),
        &rgb,
        page.width(),
        page.height(),
        image::ExtendedColorType::Rgb8,
    )?;
    Ok(out)
}

/// 글꼴에 없어 빈 네모로 나온 글자와, 걸린 주소
fn tofu(frame: &Frame, out: &mut BTreeSet<String>, links: &mut Vec<String>) {
    for (_, item) in frame.items() {
        match item {
            FrameItem::Group(g) => tofu(&g.frame, out, links),
            FrameItem::Link(Destination::Url(u), _) => links.push(u.as_str().to_string()),
            FrameItem::Text(t) => {
                for g in t.glyphs.iter().filter(|g| g.id == 0) {
                    out.insert(t.text[g.range()].to_string());
                }
            }
            _ => {}
        }
    }
}

/// 조판기의 문자열 값으로. 뜻이 있는 글자는 `\`와 `"`뿐이다
fn quoted(s: &str) -> String {
    // 풀어쓴 글자(e + ´)는 글꼴에 없을 수 있어 모아쓴 꼴로 넣는다
    let s: String = s.nfc().collect();
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

pub fn text(s: &str) -> String {
    format!("#{};", quoted(s))
}

fn link(u: &str) -> String {
    format!("#link({});", quoted(u))
}

/// 글에 건 주소. 흰 종이에서 알아보게 밑줄을 긋는다
fn labeled(t: &str, u: &str) -> String {
    format!("#link({})[#underline[{}]];", quoted(u), text(t))
}

fn strong(on: bool) -> &'static str {
    if on { "#strong[" } else { "];" }
}

/// 영문 한 글자를 1, 한글을 2로 센 폭
fn cells(w: &str) -> usize {
    w.chars().map(|c| 1 + usize::from(super::is_wide(c))).sum()
}

/// `room`보다 긴 낱말만 가운데서 줄을 바꿀 수 있게
fn fit(line: &str, room: usize) -> String {
    let each = line.split(' ').map(|w| {
        if cells(w) > room {
            loose(w)
        } else {
            w.to_string()
        }
    });
    each.collect::<Vec<_>>().join(" ")
}

/// 글 속의 코드
fn mono(t: &str) -> String {
    /// 가장 좁은 단의 반쯤
    const ROOM: usize = 28;
    format!(
        "#text(font: (\"NanumGothicCoding\", \"NanumMyeongjo\"), size: 0.92em, hyphenate: false)[{}];",
        text(&fit(t, ROOM))
    )
}

/// 칸이 이보다 작은 글씨로 줄어들지는 않는다. 그래도 넘치면 낱말 가운데서 줄을 바꾼다
const SMALLEST: f32 = 0.6;

/// 표. 그대로 두면 단 폭을 넘을 때 칸의 글자가 옆 칸과 겹친다(조판기는 띄어쓰기 없는 긴 숫자를 나누지 않는다).
/// 그래서 칸마다 나눌 수 없는 가장 긴 낱말의 폭을 재어, 모자라면 글씨를 줄인다
fn table(cols: &[String], rows: &[Vec<String>]) -> String {
    let n = super::width(cols, rows);
    let cell = |r: &[String], i: usize| one_line(r.get(i).map_or("", |c| c));
    let all = |r: &[String], split: bool| -> String {
        (0..n)
            .map(|i| {
                let c = cell(r, i);
                let c = if split { loose(&c) } else { c };
                format!("[{}], ", text(&c))
            })
            .collect()
    };
    let body = |split: bool| -> String {
        let rows: String = rows.iter().map(|r| all(r, split)).collect();
        format!("({}), ({rows})", all(cols, split))
    };
    let words: String = (0..n)
        .map(|i| {
            let each: String = std::iter::once(cols)
                .chain(rows.iter().map(|r| r.as_slice()))
                .filter_map(|r| {
                    let c = cell(r, i);
                    let w = c.split(|c: char| c == ' ' || super::is_wide(c));
                    w.max_by_key(|w| w.chars().count())
                        .filter(|w| !w.is_empty())
                        .map(|w| format!("{}, ", quoted(w)))
                })
                .collect();
            format!("({each}), ")
        })
        .collect();
    // 줄 가운데서 쪽이나 단이 바뀌면 칸의 순서가 섞여 읽힌다. 아주 긴 칸은 한 쪽에 안 들어갈 수 있어 나눈다
    let long = rows.iter().flatten().any(|c| c.chars().count() > 300);
    format!(
        "#[#set table.cell(breakable: {long})\n#fit({n}, ({words}), ({}), ({}))]\n",
        body(false),
        body(true)
    )
}

/// 넓은 표를 단 폭에 맞춘다. `words`는 칸마다 줄마다의 가장 긴 낱말, `loose`는 어디서나 줄을 바꿀 수 있는 같은 글
const FIT: &str = r#"
#let fit(n, words, plain, loose) = layout(size => {
  let pad = 16pt
  let draw(columns, inset, (head, body)) = table(
    columns: columns, inset: inset,
    table.header(repeat: false, ..head.map(strong)), table.hline(stroke: 0.7pt),
    ..body, table.hline(stroke: 0.4pt),
  )
  let widest(all) = calc.max(0pt, ..all.map(c => measure(c).width))
  let (head, body) = plain
  let whole = range(n).map(i => pad + widest((strong(head.at(i)),) + range(i, body.len(), step: n).map(j => body.at(j))))
  if whole.sum() <= size.width { return draw(n, (x: 8pt, y: 6pt), plain) }
  // 한글 한 글자는 늘 들어가야 한다
  let least = words.map(w => pad + calc.max(1em.to-absolute(), widest(w.map(x => strong(x)))))
  let k = calc.min(1, size.width / least.sum())
  let small = k < SMALLEST
  let k = calc.max(SMALLEST, k)
  let room = size.width - k * least.sum()
  let more = range(n).map(i => calc.max(0pt, whole.at(i) - least.at(i)))
  let widths = if small { least.map(w => w / least.sum() * size.width) } else {
    range(n).map(i => k * least.at(i) + if more.sum() > 0pt { room * (more.at(i) / more.sum()) } else { 0pt })
  }
  set text(size: k * 1em)
  draw(widths, (x: k * 8pt, y: 6pt), if small { loose } else { plain })
})
"#;

/// 탭을 네 칸 자리까지의 빈칸으로. 조판기의 `tab-size`는 이렇게 넣은 코드에 듣지 않는다
fn untab(line: &str) -> String {
    let (mut out, mut at) = (String::new(), 0);
    for c in line.chars() {
        let n = if c == '\t' { 4 - at % 4 } else { 1 };
        out.push(if c == '\t' { ' ' } else { c });
        out.extend(std::iter::repeat_n(' ', n - 1));
        at += n + usize::from(super::is_wide(c));
    }
    out
}

/// 어디서나 줄을 바꿀 수 있게 폭 없는 빈칸을 넣는다
fn loose(s: &str) -> String {
    s.chars().flat_map(|c| [c, '\u{200b}']).collect()
}

impl Look {
    fn cite(&self, n: &[usize]) -> String {
        if self.split_cites {
            let each: Vec<String> = n.iter().map(|n| cite_text(&[*n])).collect();
            text(&each.join(", "))
        } else {
            text(&cite_text(n))
        }
    }

    fn line(&self, l: &[Inline]) -> String {
        l.iter()
            .map(|i| match i {
                Inline::Text(t) => text(t),
                Inline::Url(u) => link(u),
                Inline::Link(t, u) => labeled(t, u),
                Inline::Cite(n) => self.cite(n),
                Inline::Code(t) => mono(t),
                Inline::Bold(on) => strong(*on).into(),
            })
            .collect()
    }

    /// 코드 상자. 적은 그대로 두되, 한 줄에 못 들어가는 긴 낱말만 가운데서 줄을 바꾼다
    fn code(&self, code: &str) -> String {
        const INSET: f64 = 8.0;
        // 고정폭 글꼴: 영문 한 글자가 반 칸, 한글이 한 칸
        let room = ((self.width * 72.0 / 25.4 - 2.0 * INSET) / (self.code / 2.0)) as usize;
        let lines: Vec<String> = code.split('\n').map(|l| fit(&untab(l), room)).collect();
        format!(
            "#block(width: 100%, inset: {INSET}pt, above: 1.6em, below: 1.6em, stroke: 0.5pt + luma(75%))[#set align(left)\n#set par(justify: false, first-line-indent: 0pt, leading: 0.6em)\n#show raw: set text(font: (\"NanumGothicCoding\", \"NanumMyeongjo\"), size: {}pt, hyphenate: false)\n#raw(block: true, {})]\n\n",
            self.code,
            quoted(&lines.join("\n"))
        )
    }

    fn figure(&self, f: &Figure, pics: &[Pic]) -> String {
        // 긴 표는 쪽을 넘어가고, 나머지는 캡션과 함께 한 쪽에 둔다
        let breaks = f.table.as_ref().is_some_and(|(_, r)| r.len() > 15);
        let mut s = format!(
            "#block(breakable: {breaks}, above: 2em, below: 2em, width: 100%)[#set par(justify: false, first-line-indent: 0pt, spacing: 0.9em)\n"
        );
        let caption = f.caption.as_ref().map_or(String::new(), |c| {
            let lines: Vec<String> = c.split('\n').map(text).collect();
            let t = format!(
                "#text(size: {}, weight: \"{}\")[{}]",
                self.caption,
                if self.bold_caption { "bold" } else { "regular" },
                lines.join("#linebreak();")
            );
            if f.table.is_none() && self.left_figure_caption {
                return format!("#block(width: 100%)[#set align(left)\n{t}]\n");
            }
            format!("#par[{t}]\n")
        });
        if self.centered && f.quote.is_none() {
            s.push_str("#set align(center)\n");
        }
        if f.caption_first {
            s.push_str(&caption);
        }
        if let Some(p) = f.picture {
            let (w, h) = pics[p].size_mm(self.width);
            s.push_str(&format!(
                "#image(\"{}\", width: {w:.1}mm, height: {h:.1}mm, alt: {})\n",
                pics[p].file,
                quoted(&f.alt)
            ));
        }
        if let Some((cols, rows)) = &f.table {
            s.push_str(&table(cols, rows));
        }
        if let Some(q) = &f.quote {
            s.push_str(&format!(
                "#block(inset: (left: 12pt), stroke: (left: 1.5pt))[{}]\n",
                text(q)
            ));
        }
        if !f.caption_first {
            s.push_str(&caption);
        }
        if let Some(t) = &f.source {
            s.push_str(&format!(
                "#par[#text(size: {})[{}]]\n",
                self.source,
                linked(t)
            ));
        }
        s.push_str("]\n\n");
        s
    }
}

fn linked(s: &str) -> String {
    doc::spans(s)
        .into_iter()
        .map(|x| match x {
            Span::Url(u) => link(&u),
            Span::Link(t, u) => labeled(&t, &u),
            Span::Text(t) => text(&t),
            Span::Cite(raw, _) => text(&raw),
            Span::Code(t) => mono(&t),
            Span::Bold(on) => strong(on).into(),
        })
        .collect()
}

fn source(title: &str, out: &[Out], pics: &[Pic], look: &Look) -> String {
    let mut s = look.set.clone();
    s.push_str("#set table(stroke: none, align: left)\n");
    s.push_str(&FIT.replace("SMALLEST", &SMALLEST.to_string()));
    if !title.is_empty() {
        s.push_str(&format!("#set document(title: {})\n", quoted(title)));
    }
    if !look.front.is_empty() {
        s.push_str(&look.front);
    } else if !title.is_empty() {
        s.push_str(&format!(
            "#block(below: 2em)[#set par(justify: false)\n#text(size: 19pt, weight: \"bold\")[{}]]\n\n",
            text(title)
        ));
    }
    s.push_str(&body(out, pics, look));
    s
}

pub fn body(out: &[Out], pics: &[Pic], look: &Look) -> String {
    let mut s = String::new();
    for o in out {
        match o {
            Out::Heading(level, number, t) => {
                let number = if number.is_empty() {
                    String::new()
                } else {
                    format!("{}#h(0.6em);", text(number))
                };
                s.push_str(&format!(
                    "#heading(level: {level})[{number}{}]\n\n",
                    look.line(t)
                ));
            }
            Out::Para(lines) => {
                let lines: Vec<String> = lines.iter().map(|l| look.line(l)).collect();
                s.push_str(&format!("#par[{}]\n\n", lines.join("#linebreak();")));
            }
            Out::List(items) => {
                let items: Vec<String> = items
                    .iter()
                    .map(|i| format!("[{}]", look.line(i)))
                    .collect();
                s.push_str(&format!("#list({})\n\n", items.join(", ")));
            }
            Out::Quote(paras) => {
                s.push_str("#block(width: 100%, inset: (left: 12pt), stroke: (left: 1.5pt), above: 1.4em, below: 1.4em)[#set par(first-line-indent: 0pt)\n");
                for p in paras {
                    let lines: Vec<String> = p.iter().map(|l| look.line(l)).collect();
                    s.push_str(&format!("#par[{}]\n\n", lines.join("#linebreak();")));
                }
                s.push_str("]\n\n");
            }
            Out::Code(_, code) => s.push_str(&look.code(code)),
            Out::Figure(f) => s.push_str(&look.figure(f, pics)),
            Out::Refs(title, items) => {
                s.push_str(&format!("#heading(level: 1)[{}]\n\n", text(title)));
                for (i, t) in items.iter().enumerate() {
                    s.push_str(&format!(
                        "#par(justify: false, first-line-indent: 0pt, hanging-indent: 1.8em, spacing: 0.9em)[#text(size: {})[{}{}]]\n\n",
                        look.refs,
                        text(&format!("[{}] ", i + 1)),
                        linked(t)
                    ));
                }
            }
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use typst::layout::Point;

    /// 글자 조각마다 쪽에서의 (왼쪽, 오른쪽, 밑줄) 자리
    fn places(f: &Frame, at: Point, out: &mut Vec<(f64, f64, f64, String)>) {
        for (p, item) in f.items() {
            let p = at + *p;
            match item {
                FrameItem::Group(g) => places(&g.frame, p, out),
                FrameItem::Text(t) => out.push((
                    p.x.to_pt(),
                    (p.x + t.width()).to_pt(),
                    p.y.to_pt(),
                    t.text.to_string(),
                )),
                _ => {}
            }
        }
    }

    #[test]
    fn code_keeps_its_indent_and_stays_inside_the_box() {
        assert_eq!(untab("\ta\tb"), "    a   b");
        assert_eq!(untab("가\tb"), "가  b");
        let code = format!("\tif x:\n        y\n{}", "z".repeat(400));
        let out = [Out::Code(String::new(), code)];
        let look = Look::default();
        let made = lay("", &out, &[], &look).unwrap();
        let mut t = Vec::new();
        places(&made.pages()[0].frame, Point::zero(), &mut t);
        // 글자가 시작하는 자리: 네 칸과 여덟 칸
        let left = t.iter().map(|p| p.0).fold(f64::MAX, f64::min);
        let lead = |word: &str| {
            let p = t.iter().find(|p| p.3.contains(word)).unwrap();
            let spaces = p.3.chars().take_while(|c| *c == ' ').count() as f64;
            ((p.0 - left) / (look.code / 2.0) + spaces).round()
        };
        assert_eq!((lead("if"), lead("y")), (4.0, 8.0));
        let edge = made.pages()[0].frame.width().to_pt() - 25.0 * 72.0 / 25.4;
        assert!(t.iter().filter(|p| p.3.contains('z')).all(|p| p.1 <= edge));
        assert!(t.iter().filter(|p| p.3.contains('z')).count() > 3);
    }

    /// 칸이 많거나 숫자가 길어도 글자가 옆 칸과 겹치거나 단 밖으로 나가지 않는다
    #[test]
    fn wide_tables_never_overlap() {
        for (cols, cell) in [
            (3, "12.5"),
            (9, "2345.678"),
            (16, "2345.678"),
            (5, "averyveryverylongidentifier_without_any_break"),
            (4, "아주 긴 한글 문장이 들어 있는 칸이다"),
        ] {
            let row =
                |r: usize| -> Vec<String> { (0..cols).map(|c| format!("{r}{c}{cell}")).collect() };
            let f = Figure {
                table: Some((
                    (0..cols).map(|c| format!("이름{c}")).collect(),
                    (1..4).map(row).collect(),
                )),
                ..Default::default()
            };
            let out = [Out::Figure(f)];
            for look in [Look::default(), {
                use crate::convert::{Format, paper};
                paper::front(Format::Kcc, "", &paper::PaperInfo::default(), None).look
            }] {
                let made = lay("", &out, &[], &look).unwrap();
                for page in made.pages() {
                    let mut t = Vec::new();
                    places(&page.frame, Point::zero(), &mut t);
                    let right = page.frame.width().to_pt();
                    for (i, a) in t.iter().enumerate() {
                        assert!(a.1 < right, "쪽 밖: {a:?}");
                        for b in &t[i + 1..] {
                            let same = (a.2 - b.2).abs() < 1.0;
                            let over = a.0.max(b.0) + 0.2 < a.1.min(b.1);
                            assert!(!(same && over), "{cols}칸에서 겹침: {a:?} {b:?}");
                        }
                    }
                }
            }
        }
    }
}
