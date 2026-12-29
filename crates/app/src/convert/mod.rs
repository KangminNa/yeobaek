//! 변환(11-4, 11-5): 본문의 형식만 바꾼다. 블로그용 HTML과 마크다운, PDF([`pdf`]), Word([`docx`]), 학회 형식([`paper`]).
//!
//! - 모델을 부르지 않고 네트워크로 나가는 것도 없다. 문장은 바꾸지 않는다. 바꾸는 것은 표시(`# `, `- `)와 출처 번호,
//!   흩어진 출처 목록(하나로 모음), 블록(표·그림·인용)이다.
//! - "문장 변경 0곳"은 만든 결과를 다시 읽어서 센다([`audit`]). 마크다운은 표준 해석기로 풀어서 읽는다. 원문의 모든 줄이
//!   차례대로 있고, 그 밖의 줄은 앱이 더했다고 밝힌 것(캡션, 표의 칸, 출처)뿐이어야 한다. 하나라도 어긋나면 저장하지 않는다.
//!   PDF는 만든 파일에서 글자를 뽑아 견준다. 줄이 쪽의 폭에 맞춰 나뉘므로 띄어쓰기는 보지 못한다([`audit_stream`]).
//! - 도표는 화면이 그려 PNG로 준다(글꼴이 화면에 있다). 앱은 그림 꼴인지, 본문에 있는 도표 블록인지 본다.
//! - 저장은 글 폴더 `변환/<형식>/`에. 이미 있으면 번호를 붙여 새로 만들고 덮어쓰지 않는다.
//! - 블록 제목은 모델이 지은 글이라 넣지 않는다. 사용자가 쓴 캡션만 나간다. AI 그림 표시는 늘 붙는다.

mod audit;
pub(crate) mod cites;
mod docx;
pub(crate) mod html;
mod markdown;
mod paper;
mod pdf;
mod read;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::json;
use yeobaek_brain::block::{BlockData, BlockKind};
use yeobaek_core::doc;
use yeobaek_core::text::one_line;
use yeobaek_store::kind;

use crate::session::{Session, db_path, write_atomically};

use self::audit::{
    Line, Marks, added_lines, audit, audit_stream, own_lines, plain_text, visible_lines,
};
use self::html::{html, page};
use self::markdown::{markdown, md_to_html};
pub use self::paper::PaperInfo;
use self::read::{build, top_number};

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    Html,
    Markdown,
    Pdf,
    Docx,
    Acm,
    Ieee,
    Kcc,
}

impl Format {
    fn folder(self) -> &'static str {
        match self {
            Self::Html => "블로그-HTML",
            Self::Markdown => "블로그-마크다운",
            Self::Pdf => "PDF",
            Self::Docx => "Word",
            Self::Acm => "ACM",
            Self::Ieee => "IEEE",
            Self::Kcc => "KCC",
        }
    }
    fn file(self) -> &'static str {
        match self {
            Self::Html => "글.html",
            Self::Markdown => "글.md",
            Self::Pdf | Self::Acm | Self::Ieee | Self::Kcc => "글.pdf",
            Self::Docx => "글.docx",
        }
    }
    fn is_paper(self) -> bool {
        matches!(self, Self::Acm | Self::Ieee | Self::Kcc)
    }
    /// 앱이 더하는 말(캡션, 출처)이 영어인가
    fn is_english(self) -> bool {
        matches!(self, Self::Acm | Self::Ieee)
    }
    /// 붙여 넣어 쓰는 형식인가. 아니면 파일로만 나간다
    fn is_blog(self) -> bool {
        matches!(self, Self::Html | Self::Markdown)
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct ConvertAsk {
    pub format: Format,
    pub title: String,
    /// 도표 블록 번호 → 화면이 그린 PNG(base64)
    #[serde(default)]
    pub charts: HashMap<i64, String>,
    /// 학회 형식의 저자 정보. 있으면 글 옆에 기억한다
    #[serde(default)]
    pub paper: Option<PaperInfo>,
    #[serde(default)]
    pub save: bool,
}

/// 변환 화면을 열 때의 처음 값
#[derive(Debug, Serialize)]
pub struct Start {
    pub title: String,
    pub paper: PaperInfo,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ConvertView {
    /// 미리보기(HTML 문서 하나. 스크립트 없음). 화면은 막아 둔 틀(sandbox)에 넣는다
    pub preview: String,
    /// 붙여 넣을 조각(제목 없음, 그림은 `data:`)
    pub rich: String,
    pub plain: String,
    /// 파일에 저장할 글(HTML 문서나 마크다운). PDF와 Word는 비어 있다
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
    /// 크기, 앱이 붙인 절 번호(학회 형식), 글
    Heading(usize, String, Vec<Inline>),
    Para(Vec<Vec<Inline>>),
    List(Vec<Vec<Inline>>),
    /// 문단마다의 줄
    Quote(Vec<Vec<Vec<Inline>>>),
    /// 언어 이름과 적은 그대로의 코드
    Code(String, String),
    Figure(Figure),
    Refs(String, Vec<String>),
}

enum Inline {
    Text(String),
    Cite(Vec<usize>),
    Url(String),
    /// 글과 주소
    Link(String, String),
    Code(String),
    /// 여기서부터 굵게(참), 여기까지(거짓). 늘 짝이 맞는다
    Bold(bool),
}

#[derive(Default)]
struct Figure {
    picture: Option<usize>,
    alt: String,
    table: Option<(Vec<String>, Vec<Vec<String>>)>,
    quote: Option<String>,
    caption: Option<String>,
    /// 캡션이 표 위에(학회 형식)
    caption_first: bool,
    source: Option<String>,
}

struct Pic {
    file: String,
    mime: &'static str,
    bytes: Vec<u8>,
    /// 점의 수. 읽지 못하면 없다
    size: Option<(u32, u32)>,
}

impl Pic {
    /// 종이에 놓을 크기(mm): 화면 크기(96dpi)대로, 본문 폭과 한 쪽을 넘지 않게
    fn size_mm(&self, width: f64) -> (f64, f64) {
        let (w, h) = self.size.unwrap_or((4, 3));
        let (w, h) = (f64::from(w.max(1)), f64::from(h.max(1)));
        let k = (25.4_f64 / 96.0).min(width / w).min(190.0 / h);
        (w * k, h * k)
    }

    /// Word의 옛 판은 WebP를 모른다. PNG로 바꾼다(그림은 그대로)
    fn for_word(&mut self) -> Result<(), String> {
        if self.mime != "image/webp" {
            return Ok(());
        }
        let fail = |e: image::ImageError| format!("그림을 Word에 맞게 바꾸지 못했습니다: {e}");
        let mut out = std::io::Cursor::new(Vec::new());
        image::load_from_memory(&self.bytes)
            .and_then(|i| i.write_to(&mut out, image::ImageFormat::Png))
            .map_err(fail)?;
        self.bytes = out.into_inner();
        self.mime = "image/png";
        self.file = self.file.replace(".webp", ".png");
        Ok(())
    }
}

fn picture_size(bytes: &[u8]) -> Option<(u32, u32)> {
    image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()
}

/// 표의 칸 수. 짧은 줄은 빈칸으로 채운다
fn width(cols: &[String], rows: &[Vec<String>]) -> usize {
    rows.iter()
        .map(Vec::len)
        .chain([cols.len(), 1])
        .max()
        .unwrap_or(1)
}

struct Built {
    out: Vec<Out>,
    pictures: Vec<Pic>,
    changes: Vec<String>,
    blanks: Vec<String>,
    before: Vec<String>,
    /// 번호나 출처가 어긋난 곳. 하나라도 있으면 내보내지 않는다
    wrong: Vec<String>,
}

/// 낱말 가운데서도 줄을 바꿀 수 있는 글자(한중일)
fn is_wide(c: char) -> bool {
    matches!(c as u32, 0x1100..=0x11ff | 0x2e80..=0xd7ff | 0xf900..=0xfaff | 0xff00..=0xffef | 0x20000..=0x3ffff)
}

fn short(s: &str) -> String {
    let s = one_line(s);
    if s.chars().count() <= 40 {
        s
    } else {
        format!("{}…", s.chars().take(40).collect::<String>())
    }
}

fn is_web(s: &str) -> bool {
    s.starts_with("https://") || s.starts_with("http://")
}

/// 저장할 파일들: 이름과 내용
pub(crate) type Files = Vec<(String, Vec<u8>)>;

/// 변환할 거리. 글의 사본이라 오래 걸려도 쓰기를 막지 않는다
pub struct Job {
    text: String,
    title: String,
    format: Format,
    info: PaperInfo,
    blocks: HashMap<i64, BlockIn>,
    /// 앱이 넣은 글이 있는 줄과 요청 번호
    made: Vec<(usize, i64, usize)>,
    /// AI가 쓴 글에 남은 빈칸
    open: Vec<String>,
}

/// 변환한 결과. 아직 파일로 쓰지 않았다
pub struct Made {
    pub view: ConvertView,
    format: Format,
    pub(crate) files: Files,
}

impl Job {
    pub fn run(&self) -> Result<Made, String> {
        let (mut view, files) = convert(
            &self.text,
            &self.title,
            self.format,
            &self.info,
            &self.blocks,
            &self.made,
        )?;
        let open = self.open.iter();
        view.blanks
            .extend(open.map(|b| format!("AI가 쓴 글의 빈칸이 남아 있습니다: {b}")));
        Ok(Made {
            view,
            format: self.format,
            files,
        })
    }
}

fn data_url(mime: &str, bytes: &[u8]) -> String {
    format!("data:{mime};base64,{}", B64.encode(bytes))
}

fn convert(
    text: &str,
    title: &str,
    format: Format,
    info: &PaperInfo,
    blocks: &HashMap<i64, BlockIn>,
    made: &[(usize, i64, usize)],
) -> Result<(ConvertView, Files), String> {
    let title = one_line(title);
    // 편집기는 홀로 있는 \r도 줄바꿈으로 본다
    let text = &text.replace("\r\n", "\n").replace('\r', "\n");
    let mut b = build(text, blocks, made, format);
    if title.is_empty() {
        b.blanks.insert(0, "글 제목이 비었습니다".into());
    }
    let parts = doc::parse(text);
    let top = top_number(&parts);
    let mut own = own_lines(text, &parts);
    let look = format
        .is_paper()
        .then(|| lay_out(&mut b, &mut own, text, &title, format, info));
    let marks = Marks::of(text);
    let added = |numbered, bullets| added_lines(&title, &b.out, numbered, bullets);
    let file = |i: usize| b.pictures[i].file.clone();
    let inline = |i: usize| data_url(b.pictures[i].mime, &b.pictures[i].bytes);
    let mut v = ConvertView {
        preview: String::new(),
        rich: String::new(),
        plain: String::new(),
        source: String::new(),
        audit: Audit::default(),
        changes: vec![],
        blanks: vec![],
        before: vec![],
        saved: None,
    };
    let pictures = || b.pictures.iter().map(|p| (p.file.clone(), p.bytes.clone()));
    let mut files: Files;
    match format {
        Format::Html => {
            v.source = page(&title, &html(&b.out, file));
            v.rich = html(&b.out, inline);
            v.preview = page(&title, &v.rich);
            v.plain = plain_text(&v.rich);
            v.audit = audit(&own, top, &added(false, false), &visible_lines(&v.source));
            marks.check_html(&v.source, &mut v.audit);
            files = pictures().collect();
            files.push((format.file().into(), v.source.clone().into_bytes()));
        }
        Format::Markdown => {
            v.source = markdown(&title, &b.out, file);
            v.plain = v.source.clone();
            let checked = md_to_html(&v.source);
            // 미리보기는 저장할 마크다운을 푼 것에 그림만 끼운다
            let mut shown = checked.clone();
            for (i, p) in b.pictures.iter().enumerate() {
                shown = shown.replace(
                    &format!("<img src=\"{}\"", p.file),
                    &format!("<img src=\"{}\"", inline(i)),
                );
            }
            v.preview = page("", &shown);
            v.audit = audit(&own, top, &added(false, false), &visible_lines(&checked));
            marks.check_html(&checked, &mut v.audit);
            files = pictures().collect();
            files.push((format.file().into(), v.source.clone().into_bytes()));
        }
        Format::Pdf | Format::Acm | Format::Ieee | Format::Kcc => {
            let two_columns = look.is_some();
            let (look, lines) = match look {
                // 제목은 앞부분에 들어 있다
                Some(f) => {
                    let mut lines = f.added;
                    lines.extend(added_lines("", &b.out, true, true));
                    (f.look, lines)
                }
                None => (pdf::Look::default(), added(true, true)),
            };
            let made = pdf::render(&title, &b.out, &b.pictures, &look)?;
            let read =
                yeobaek_library::extract::extract(yeobaek_library::extract::Kind::Pdf, &made.pdf)
                    .map_err(|e| format!("만든 PDF를 다시 읽어 확인하지 못했습니다: {e}"))?;
            let read: Vec<String> = read.into_iter().map(|p| p.text).collect();
            v.audit = audit_stream(&own, top, &lines, &read, look.numbered);
            marks.check_links(&made.links, &mut v.audit);
            if !made.missing.is_empty() {
                // 글자는 파일에 있어도 읽는 사람에게는 빈 네모다
                v.audit.changed = v.audit.changed.max(made.missing.len());
                v.audit.examples.insert(
                    0,
                    format!(
                        "글꼴에 없어 빈 네모로 나오는 글자: {}. 글에서 바꾸거나 Word로 내보내세요",
                        made.missing.join(" ")
                    ),
                );
            }
            v.preview = paper(&made);
            b.changes.push(if two_columns {
                format!("{} 형식 {}쪽으로 조판(2단)", format.folder(), made.pages)
            } else {
                format!(
                    "A4 {}쪽으로 조판(여백 25mm, 나눔명조 11pt, 쪽 번호)",
                    made.pages
                )
            });
            b.blanks.extend(paper::pages(format, made.pages));
            files = vec![(format.file().into(), made.pdf)];
        }
        Format::Docx => {
            v.preview = page(&title, &html(&b.out, inline));
            for p in &mut b.pictures {
                p.for_word()?;
            }
            let made = docx::render(&title, &b.out, &b.pictures)?;
            v.audit = audit(
                &own,
                top,
                &added_lines(&title, &b.out, true, false),
                &docx::read_lines(&made)?,
            );
            marks.check_links(&docx::read_links(&made)?, &mut v.audit);
            marks.check_code(&docx::read_code(&made)?, &mut v.audit);
            b.changes.push(
                "A4, 여백 25mm, 맑은 고딕 11pt, 쪽 번호. 제목과 목록은 Word의 스타일로".into(),
            );
            b.before.push(
                "미리보기는 내용만 보입니다. 쪽 나눔과 글꼴은 Word에서 열어 확인하세요".into(),
            );
            files = vec![(format.file().into(), made)];
        }
    }
    v.audit.changed += b.wrong.len();
    for w in b.wrong.drain(..).rev() {
        v.audit.examples.insert(0, w);
    }
    (v.changes, v.blanks, v.before) = (b.changes, b.blanks, b.before);
    Ok((v, files))
}

/// 학회 형식의 앞부분을 떼고 절 번호와 점검 목록을 더한다
fn lay_out(
    b: &mut Built,
    own: &mut Vec<Line>,
    text: &str,
    title: &str,
    format: Format,
    info: &PaperInfo,
) -> paper::Front {
    let info = info.tidy();
    let abs = paper::take_abstract(&mut b.out);
    if let Some(a) = &abs {
        // 절 제목은 형식의 이름으로 바뀐다. 요약의 글은 그대로 견준다
        if let Some(i) = own.iter().position(|l| l.text == one_line(&a.heading)) {
            own.remove(i);
        }
        b.changes.push(format!(
            "맨 앞의 \"{}\" 절을 이 형식의 요약 자리로",
            one_line(&a.heading)
        ));
    }
    let numbered = paper::number_headings(&mut b.out, format);
    if numbered > 0 {
        b.changes
            .push(format!("절 제목 {numbered}개 앞에 번호를 붙임"));
    }
    let refs = match b.out.last() {
        Some(Out::Refs(_, items)) => items.len(),
        _ => 0,
    };
    paper::check(
        format,
        &info,
        text,
        abs.is_some(),
        refs,
        &mut b.blanks,
        &mut b.before,
    );
    paper::front(format, title, &info, abs.as_ref())
}

/// PDF 미리보기: 조판한 쪽을 그림으로 늘어놓는다(화면의 웹뷰는 PDF를 그리지 못한다)
fn paper(made: &pdf::Paper) -> String {
    let mut h = String::from(
        "<!DOCTYPE html>\n<html lang=\"ko\">\n<head>\n<meta charset=\"utf-8\">\n<style>body{margin:0;padding:12px;background:#eee;font-family:system-ui,sans-serif;font-size:13px}img{display:block;width:100%;margin:0 0 12px;background:#fff}</style>\n</head>\n<body>\n",
    );
    for (i, p) in made.shown.iter().enumerate() {
        h.push_str(&format!(
            "<img src=\"{}\" alt=\"{}쪽\">\n",
            data_url("image/png", p),
            i + 1
        ));
    }
    if made.pages > made.shown.len() {
        h.push_str(&format!(
            "<p>{}쪽부터는 저장한 파일에서 보세요</p>\n",
            made.shown.len() + 1
        ));
    }
    h.push_str("</body>\n</html>\n");
    h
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

/// 글의 제목: 서재의 글이면 폴더 이름, 아니면 파일 이름. 못 쓰는 글자 대신 쓴 글자는 되돌린다
pub(crate) fn title_of(path: &Path) -> String {
    let name = |p: &Path, whole: bool| {
        let n = if whole { p.file_name() } else { p.file_stem() };
        yeobaek_library::title_of_folder(n.and_then(|s| s.to_str()).unwrap_or(""))
    };
    match name(path, false) {
        s if s == "본문" => path.parent().map(|p| name(p, true)).unwrap_or_default(),
        s => s,
    }
}

impl Session {
    /// 처음 제목: 서재의 글이면 폴더 이름, 아니면 파일 이름
    pub fn default_title(&self) -> String {
        title_of(self.path())
    }

    fn paper_path(&self) -> Result<PathBuf, String> {
        Ok(db_path(self.path())?.with_extension("paper.json"))
    }

    /// 이 글에 적어 둔 변환용 제목과 저자 정보. 없으면 빈칸
    pub fn paper_info(&self) -> Result<PaperInfo, String> {
        let path = self.paper_path()?;
        let bad = |e: String| format!("저자 정보를 읽지 못했습니다({}): {e}", path.display());
        match std::fs::read_to_string(&path) {
            Ok(s) => serde_json::from_str(&s).map_err(|e| bad(e.to_string())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(PaperInfo::default()),
            Err(e) => Err(bad(e.to_string())),
        }
    }

    /// 변환 화면에 처음 보일 것: 전에 고친 제목이 있으면 그것
    pub fn convert_start(&self) -> Result<Start, String> {
        let paper = self.paper_info()?;
        let title = match paper.title.trim() {
            "" => self.default_title(),
            t => t.to_string(),
        };
        Ok(Start { title, paper })
    }

    /// 제목과 저자 정보를 글의 기록 옆에 둔다. 달라졌을 때만 쓴다.
    /// 제목이 폴더 이름과 같으면 적지 않는다(폴더 이름을 바꾸면 따라간다)
    pub fn save_paper_info(&self, info: &PaperInfo) -> Result<(), String> {
        let mut info = info.clone();
        if info.title.trim() == self.default_title() {
            info.title.clear();
        }
        if self.paper_info()? == info {
            return Ok(());
        }
        self.in_place()?;
        let text = serde_json::to_string_pretty(&info).map_err(|e| e.to_string())?;
        write_atomically(&self.paper_path()?, &text)
    }

    /// 변환할 거리를 모은다(글과 블록의 사본)
    pub fn convert_job(&self, ask: &ConvertAsk) -> Result<Job, String> {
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
        Ok(Job {
            made: self.prov.makes_by_line(&text),
            text,
            title: ask.title.clone(),
            format: ask.format,
            info: ask.paper.clone().unwrap_or_default(),
            blocks,
            open: self.open_blanks()?,
        })
    }

    /// 글 폴더 `변환/`에 쓴다. 문장이 달라졌으면 쓰지 않는다
    pub fn save_converted(&mut self, made: Made, at_ms: u64) -> Result<ConvertView, String> {
        let Made {
            mut view,
            format,
            files,
        } = made;
        if view.audit.changed > 0 {
            return Err(format!(
                "문장이 {}곳 달라져 저장하지 않았습니다",
                view.audit.changed
            ));
        }
        self.in_place()?;
        let parent = match self.blocks_dir().strip_prefix(self.folder().join("블록")) {
            Ok(own) => self.folder().join("변환").join(own),
            Err(_) => self.folder().join("변환"),
        };
        let dir = new_folder(&parent, format.folder())?;
        let write = |name: &str, bytes: &[u8]| {
            std::fs::write(dir.join(name), bytes)
                .map_err(|e| format!("저장하지 못했습니다 ({name}): {e}"))
        };
        for (name, bytes) in &files {
            write(name, bytes)?;
        }
        let data = json!({
            "format": format,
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
