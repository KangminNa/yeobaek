//! PDF로(11-5). 조판기(Typst)를 앱 안에서 돌린다. 네트워크도 다른 프로그램도 쓰지 않는다.
//!
//! - 글은 모두 문자열 값(`#"…"`)으로 넣는다. 조판기의 표시 문법으로 읽히는 글자가 없다.
//! - 글꼴은 앱에 든 것(나눔명조, 학회 형식의 영문 글꼴). 없는 글자만 이 컴퓨터의 글꼴에서 찾고, 거기에도 없으면 알린다(빈 네모로 나오므로).

use std::collections::BTreeSet;
use std::sync::LazyLock;

use typst::diag::{FileError, FileResult};
use typst::foundations::{Bytes, Datetime, Duration, Smart};
use typst::layout::{Frame, FrameItem};
use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt, World};
use typst_kit::fonts::FontStore;
use typst_layout::PagedDocument;

use super::{Figure, Inline, Out, Pic, cite_text};
use yeobaek_core::doc::{self, Span};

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
}

pub fn render(title: &str, out: &[Out], pics: &[Pic], look: &Look) -> Result<Paper, String> {
    let fail = |why: &str| format!("PDF를 만들지 못했습니다: {why}");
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
    let why = |e: &typst::ecow::EcoVec<typst::diag::SourceDiagnostic>| {
        fail(e.first().map_or("알 수 없음", |d| d.message.as_str()))
    };
    let made = made.map_err(|e| why(&e))?;
    let options = typst_pdf::PdfOptions {
        creator: Smart::Custom(Some("여백".into())),
        ..Default::default()
    };
    let pdf = typst_pdf::pdf(&made, &options).map_err(|e| why(&e))?;
    let shot = typst_render::RenderOptions {
        pixel_per_pt: SCALE.into(),
        ..Default::default()
    };
    let mut missing = BTreeSet::new();
    for p in made.pages() {
        tofu(&p.frame, &mut missing);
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
    })
}

/// 미리보기용 PNG. 작게보다 빠르게 누른다(기본 방식은 쪽마다 0.5초)
fn quick_png(page: &tiny_skia::Pixmap) -> image::ImageResult<Vec<u8>> {
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    // 종이가 불투명한 흰색이라 투명도는 버려도 같다
    let rgb: Vec<u8> = page
        .data()
        .chunks_exact(4)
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

/// 글꼴에 없어 빈 네모로 나온 글자
fn tofu(frame: &Frame, out: &mut BTreeSet<String>) {
    for (_, item) in frame.items() {
        match item {
            FrameItem::Group(g) => tofu(&g.frame, out),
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
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

pub fn text(s: &str) -> String {
    format!("#{};", quoted(s))
}

fn link(u: &str) -> String {
    format!("#link({});", quoted(u))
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
                Inline::Cite(n) => self.cite(n),
            })
            .collect()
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
            let n = super::width(cols, rows);
            let row = |r: &[String], bold: bool| -> String {
                (0..n)
                    .map(|i| {
                        let c = text(&super::squash(r.get(i).map_or("", |c| c)));
                        if bold {
                            format!("[#strong[{c}]], ")
                        } else {
                            format!("[{c}], ")
                        }
                    })
                    .collect()
            };
            s.push_str(&format!(
                "#table(columns: {n}, table.header(repeat: false, {}), table.hline(stroke: 0.7pt), {}table.hline(stroke: 0.4pt))\n",
                row(cols, true).trim_end_matches(", "),
                rows.iter().map(|r| row(r, false)).collect::<String>()
            ));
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
            Span::Text(t) => text(&t),
            Span::Cite(n) => text(&cite_text(&n)),
        })
        .collect()
}

fn source(title: &str, out: &[Out], pics: &[Pic], look: &Look) -> String {
    let mut s = look.set.clone();
    s.push_str("#set table(stroke: none, inset: (x: 8pt, y: 6pt), align: left)\n");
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
