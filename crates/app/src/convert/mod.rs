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

mod docx;
mod paper;
mod pdf;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::json;
use unicode_normalization::UnicodeNormalization;
use yeobaek_brain::block::{BlockData, BlockKind, picture_ext, picture_mime};
use yeobaek_core::doc::{self, Part, Span};
use yeobaek_core::text::sentences;
use yeobaek_store::kind;

pub use paper::PaperInfo;

use crate::session::{Session, db_path, write_atomically};

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;
const STYLE: &str = "body{max-width:680px;margin:40px auto;padding:0 20px;font-family:system-ui,sans-serif;font-size:17px;line-height:1.8;color:#111}\
figure{margin:1.6em 0}img{max-width:100%;height:auto}table{border-collapse:collapse}th,td{padding:4px 12px;border-bottom:1px solid #ddd;text-align:left}\
figcaption,.source{color:#555;font-size:.85em}blockquote{margin:0;padding-left:14px;border-left:3px solid #111}li,p,td{overflow-wrap:anywhere}";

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

/// 사용자가 적지 않았을 때 출처 목록의 제목
fn ref_title(format: Format) -> &'static str {
    match format {
        Format::Acm | Format::Ieee => "References",
        Format::Kcc => "참고 문헌",
        _ => "참고 자료",
    }
}

fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 낱말 가운데서도 줄을 바꿀 수 있는 글자(한중일)
fn is_wide(c: char) -> bool {
    matches!(c as u32, 0x1100..=0x11ff | 0x2e80..=0xd7ff | 0xf900..=0xfaff | 0xff00..=0xffef | 0x20000..=0x3ffff)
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

/// 같은 출처 줄인가. 주소 끝의 `/`만 봐준다
fn same_ref(a: &str, b: &str) -> bool {
    a.trim_end_matches('/') == b.trim_end_matches('/')
}

/// 줄을 읽되, 어느 목록에도 없는 번호(`top`보다 큰 것)가 든 대괄호는 출처 표시가 아니라 글자다(`[2019-2023]`)
fn cited_spans(line: &str, top: usize) -> Vec<Span> {
    doc::spans(line)
        .into_iter()
        .map(|s| match s {
            Span::Cite(raw, ns) if ns.iter().any(|n| *n > top) => Span::Text(raw),
            s => s,
        })
        .collect()
}

/// 가장 긴 출처 목록의 줄 수. 목록의 번호는 1부터 이어진다
fn top_number(parts: &[Part]) -> usize {
    let len = |p: &Part| match p {
        Part::Refs { items, .. } => items.len(),
        _ => 0,
    };
    parts.iter().map(len).max().unwrap_or(0)
}

/// 흩어진 출처 목록과 번호를 하나로 잇는다. 번호는 본문에서 처음 부른 차례
struct Refs<'a> {
    lists: Vec<(usize, &'a [(usize, String)])>,
    top: usize,
    /// 새 목록. 줄이 통째로 같을 때만([`same_ref`]) 하나로 합친다(주소가 같아도 쪽수가 다를 수 있다)
    order: Vec<String>,
    cited: BTreeSet<usize>,
    renumbered: usize,
    /// 맞는 출처가 없는 표시: 적은 그대로, 번호, 그 줄
    unknown: Vec<(String, Vec<usize>, String)>,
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
        let text = squash(text);
        if let Some(i) = self.order.iter().position(|t| same_ref(t, &text)) {
            return i + 1;
        }
        self.order.push(text);
        self.order.len()
    }

    fn line(&mut self, at: usize, line: &str) -> Vec<Inline> {
        for s in doc::spans(line) {
            if let Span::Cite(raw, ns) = s
                && ns.iter().any(|n| *n > self.top)
            {
                self.unknown.push((raw, ns, short(line)));
            }
        }
        cited_spans(line, self.top)
            .into_iter()
            .map(|s| match s {
                Span::Text(t) => Inline::Text(t),
                Span::Url(u) => Inline::Url(u),
                Span::Cite(raw, ns) => {
                    let found: Option<Vec<String>> = ns
                        .iter()
                        .map(|n| self.find(at, *n).map(String::from))
                        .collect();
                    let Some(found) = found else {
                        return Inline::Text(raw);
                    };
                    let mut new: Vec<usize> = Vec::new();
                    for t in &found {
                        let n = self.number(t);
                        self.cited.insert(n);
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

/// 목록에 있는 번호와 없는 번호를 한 대괄호에서 함께 부르는가
fn half_known(p: &Part, top: usize) -> bool {
    let lines = match p {
        Part::Heading(_, t) => std::slice::from_ref(t),
        Part::Para(l) | Part::List(l) => l,
        _ => return false,
    };
    lines.iter().flat_map(|l| doc::spans(l)).any(|s| {
        matches!(s, Span::Cite(_, ns) if ns.iter().any(|n| *n > top) && ns.iter().any(|n| *n <= top))
    })
}

fn build(text: &str, blocks: &HashMap<i64, BlockIn>, format: Format) -> Built {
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
        top: top_number(&parts),
        order: vec![],
        cited: BTreeSet::new(),
        renumbered: 0,
        unknown: vec![],
    };
    // 목록에 없는 번호와 있는 번호를 함께 부른 곳(`[1, 9]`)이 있으면 번호를 바꾸지 않는다. 그곳의 1이 다른 자료를 가리키게 된다
    let total: usize = refs.lists.iter().map(|l| l.1.len()).sum();
    if let [(_, items)] = refs.lists[..]
        && parts.iter().any(|p| half_known(p, refs.top))
    {
        refs.order = items.iter().map(|(_, t)| squash(t)).collect();
    }
    let mut b = Built {
        out: vec![],
        pictures: vec![],
        changes: vec![],
        blanks: vec![],
        before: vec![],
        wrong: vec![],
    };
    let (mut headings, mut lists, mut figures, mut tables, mut quotes) = (0, 0, 0, 0, 0);
    let mut own_sources = false;
    for (at, p) in parts.iter().enumerate() {
        match p {
            Part::Heading(level, t) => {
                headings += 1;
                b.out
                    .push(Out::Heading(*level, String::new(), refs.line(at, t)));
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
                            size: picture_size(bytes),
                            bytes: bytes.clone(),
                        });
                        f.picture = Some(b.pictures.len() - 1);
                        paper::caption(format, false, figures, &caption)
                    }
                    BlockKind::Table => {
                        tables += 1;
                        f.table = Some((data.columns.clone(), data.rows.clone()));
                        f.caption_first = format.is_paper();
                        paper::caption(format, true, tables, &caption)
                    }
                    BlockKind::Quote => {
                        quotes += 1;
                        f.quote = data.quote.as_ref().map(|q| squash(&q.text));
                        (String::new(), caption.clone())
                    }
                };
                let (label, full) = label;
                if caption.is_empty() && block.kind != BlockKind::Quote {
                    b.blanks
                        .push(format!("{label}(블록 {id}): 캡션이 비었습니다"));
                }
                f.caption = (!full.is_empty()).then_some(full);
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
                    sources.push(if format.is_english() {
                        format!("AI-generated image · {}", img.model)
                    } else {
                        format!("AI가 만든 그림 · {}", img.model)
                    });
                } else if !sources.is_empty() {
                    let name = if format.is_english() {
                        "Source"
                    } else {
                        "출처"
                    };
                    sources[0] = format!("{name}: {}", sources[0]);
                }
                f.source = (!sources.is_empty()).then(|| sources.join("; "));
                b.out.push(Out::Figure(f));
            }
        }
    }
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
    for (raw, ns, l) in &refs.unknown {
        b.blanks.push(format!("번호에 맞는 출처가 없습니다: {l}"));
        if refs.lists.len() > 1 && ns.iter().any(|n| *n <= refs.order.len()) {
            b.wrong.push(format!(
                "{raw}: 출처 목록이 여럿인데 이 번호는 어느 목록에도 다 있지 않아, 번호를 이으면 다른 자료를 가리킵니다. 번호를 고쳐 주세요"
            ));
        }
    }
    // 적은 출처 줄이 하나도 빠지지 않았는가
    for p in &parts {
        if let Part::Refs { items, .. } = p {
            for (_, t) in items {
                if !refs.order.iter().any(|o| same_ref(o, &squash(t))) {
                    b.wrong.push(short(t));
                }
            }
        }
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
    let uncited = refs.order.len() - refs.cited.len();
    count(
        &mut b.before,
        uncited,
        format!("본문에서 부르지 않은 출처가 {uncited}개 있습니다"),
    );
    if own_sources {
        b.before
            .push("서재 자료의 이름이 블록 출처로 나갑니다. 공개해도 되는 이름인지 보세요".into());
    }
    if !b.pictures.is_empty() && format.is_blog() {
        b.before.push(
            "붙여 넣을 때 그림을 받지 않는 블로그가 있습니다. 빠졌으면 저장한 폴더의 그림을 올리세요".into(),
        );
    }
    if quotes > 0 {
        b.before.push("인용한 구절의 이용 조건을 확인하세요".into());
    }
    if !refs.order.is_empty() {
        b.out.push(Out::Refs(
            title.unwrap_or_else(|| ref_title(format).into()),
            refs.order,
        ));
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
            Span::Cite(raw, _) => esc(&raw),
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
            Out::Heading(level, _, t) => {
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
            Span::Cite(raw, _) => out.push_str(&md(&raw, false)),
        }
    }
    out
}

/// 제목 끝의 #은 표시로 읽혀 사라진다
fn md_ending(t: String) -> String {
    let kept = t.trim_end_matches('#').len();
    format!("{}{}", &t[..kept], "\\#".repeat(t.len() - kept))
}

fn markdown(title: &str, out: &[Out], src: impl Fn(usize) -> String) -> String {
    let mut m: Vec<String> = Vec::new();
    if !title.is_empty() {
        m.push(format!("# {}", md_ending(md(title, false))));
    }
    for o in out {
        match o {
            Out::Heading(level, _, t) => {
                m.push(format!(
                    "{} {}",
                    "#".repeat(level + 1),
                    md_ending(md_line(t))
                ));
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
    text_lines(body, |tag| !INLINE.contains(&tag.trim_start_matches('/')))
}

/// 태그를 떼고 글자를 풀어 줄로. `breaks`는 줄을 가르는 태그인가(닫는 태그는 `/`로 시작)
fn text_lines(body: &str, breaks: impl Fn(&str) -> bool) -> Vec<String> {
    let mut text = String::new();
    let mut rest = body;
    while let Some(open) = rest.find('<') {
        text.push_str(&rest[..open].replace('\n', " "));
        let Some(close) = rest[open..].find('>') else {
            break;
        };
        let name = rest[open + 1..open + close]
            .trim_end_matches('/')
            .split(' ')
            .next()
            .unwrap_or("");
        if breaks(name) {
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

/// 보이지 않는 글자(제어 글자, 폭 없는 글자)는 견주지 않는다. 형식에 따라 넣을 수 없는 것이 있다
fn is_hidden(c: char) -> bool {
    (c.is_control() && !c.is_whitespace())
        || matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}'
            | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{fffe}' | '\u{ffff}')
}

/// 원문에서 결과에 그대로 있어야 할 줄. 구조로 읽은 것([`doc::parse`])과 따로 원문 줄에서 바로 뽑는다:
/// 자리 줄과, 출처로 나간 줄만 뺀다
fn own_lines(text: &str, parts: &[Part]) -> Vec<String> {
    // `[01]`과 `[1]`은 같은 번호다
    let plain = |l: &str| match doc::numbered(l) {
        Some((n, t)) => format!("[{n}] {}", squash(&t)),
        None => squash(l),
    };
    let mut listed: Vec<String> = Vec::new();
    for p in parts {
        if let Part::Refs { title, items } = p {
            listed.extend(title.iter().map(|t| squash(t)));
            listed.extend(items.iter().map(|(n, t)| format!("[{n}] {}", squash(t))));
        }
    }
    let mut listed = listed.into_iter().peekable();
    text.lines()
        .filter(|l| !l.trim().is_empty() && doc::marker_id(l.trim_end()).is_none())
        .filter_map(|l| {
            let bare = doc::heading(l.trim_end())
                .map(|(_, t)| t)
                .or_else(|| doc::list_item(l.trim_end()))
                .unwrap_or(l);
            if listed.next_if(|x| *x == plain(bare)).is_some() {
                return None;
            }
            Some(squash(bare))
        })
        .collect()
}

/// 앱이 더했다고 밝히는 줄(차례대로)
/// `numbered`면 출처 앞에 번호를 글로 적고, `bullets`면 목록의 점이 글자로 나온다
fn added_lines(title: &str, out: &[Out], numbered: bool, bullets: bool) -> Vec<String> {
    let mut v = vec![title.to_string()];
    for o in out {
        match o {
            Out::Heading(_, number, _) => v.push(number.clone()),
            Out::Figure(f) => {
                if f.caption_first {
                    v.extend(f.caption.clone());
                }
                if let Some((cols, rows)) = &f.table {
                    v.extend(cols.iter().cloned());
                    v.extend(rows.iter().flatten().cloned());
                }
                v.extend(f.quote.clone());
                if !f.caption_first {
                    v.extend(f.caption.clone());
                }
                v.extend(f.source.clone());
            }
            Out::Refs(t, items) => {
                v.push(t.clone());
                v.extend(items.iter().enumerate().map(|(i, t)| {
                    if numbered {
                        format!("[{}] {t}", i + 1)
                    } else {
                        t.clone()
                    }
                }));
            }
            Out::List(items) if bullets => v.extend(items.iter().map(|_| "•".to_string())),
            _ => {}
        }
    }
    v.iter()
        .map(|s| squash(s))
        .filter(|s| !seen(s).is_empty())
        .collect()
}

fn count(line: &str) -> usize {
    sentences(line).len().max(1)
}

/// 보이지 않는 글자를 빼고 빈칸을 하나로 한 줄
fn seen(line: &str) -> String {
    squash(&line.replace(is_hidden, ""))
}

/// 빈 곳과 보이지 않는 글자를 뺀 글자들. 풀어쓴 한글은 모아쓴 것과, 이어 붙은 `ﬁ`는 `fi`와 같게 본다
/// (PDF에서는 어느 쪽으로 적었든 한 꼴로 읽힌다)
fn solid(t: &str) -> Vec<char> {
    let mut out = Vec::with_capacity(t.len());
    for c in t.nfc().filter(|c| !c.is_whitespace() && !is_hidden(*c)) {
        match c {
            '\u{fb00}'..='\u{fb06}' => out.extend(std::iter::once(c).nfkc()),
            c => out.push(c),
        }
    }
    out
}

/// 찾을 한 줄: 글자와, 새 번호로 바뀐 자리(`None`). 앱이 더한 줄은 `top`을 0으로 하여 글자 그대로 찾는다
type Pattern = Vec<Option<Vec<char>>>;

fn pattern(line: &str, top: usize, chars: fn(&str) -> Vec<char>) -> Pattern {
    cited_spans(line, top)
        .into_iter()
        .map(|s| match s {
            Span::Text(t) | Span::Url(t) => Some(chars(&t)),
            Span::Cite(..) => None,
        })
        .collect()
}

/// 조판이 영어 낱말을 나누며 넣었을 수도, 원문의 것일 수도 있는 하이픈: 줄 끝의 `-`와, PDF가 이 글자로 적은 것
/// (두 하이픈이 글꼴의 같은 그림을 써서 먼저 나온 쪽으로 읽힌다). 원문에 있으면 맞추고 없으면 지나간다
const BREAK: char = '\u{ad}';

/// `at`부터 `want`가 이어지면 끝난 자리
fn run_of(stream: &[char], mut at: usize, want: &[char]) -> Option<usize> {
    for w in want {
        while stream.get(at) == Some(&BREAK) && *w != '-' {
            at += 1;
        }
        let c = *stream.get(at)?;
        if c != *w && !(c == BREAK && *w == '-') {
            return None;
        }
        at += 1;
    }
    Some(at)
}

/// `at`에서 이 줄이 이어지면 끝날 수 있는 자리들. 번호 하나가 `[1], [4]`로 나뉠 수 있어(IEEE) 여럿이다
fn follow(stream: &[char], at: usize, line: &[Option<Vec<char>>]) -> Vec<usize> {
    let cite = |at: usize| {
        let rest = stream.get(at..)?.strip_prefix(&['['])?;
        let n = rest
            .iter()
            .take_while(|c| c.is_ascii_digit() || matches!(c, ',' | ' '))
            .count();
        (n > 0 && rest.get(n) == Some(&']')).then_some(at + n + 2)
    };
    let mut ends = vec![at];
    for t in line {
        let mut next = Vec::new();
        for at in ends {
            match t {
                Some(t) => next.extend(run_of(stream, at, t)),
                None => {
                    let mut end = cite(at);
                    while let Some(e) = end {
                        next.push(e);
                        end = (stream.get(e) == Some(&',')).then(|| cite(e + 1)).flatten();
                    }
                }
            }
        }
        next.sort_unstable();
        next.dedup();
        ends = next;
    }
    ends
}

/// PDF에서 뽑은 글을 원문과 견준다. 줄과 띄어쓰기는 쪽의 폭에 따라 달라지므로, 빈 곳을 뺀 글자가 처음부터 끝까지
/// 원문의 줄과 앱이 더한 줄로 차례대로 남김없이 이어지는지 본다. `numbered`면 쪽마다 끝에서 쪽 번호를 하나 뺀다
fn audit_stream(
    own: &[String],
    top: usize,
    added: &[String],
    pages: &[String],
    numbered: bool,
) -> Audit {
    let mut stream: Vec<char> = Vec::new();
    for (i, p) in pages.iter().enumerate() {
        let mut p: Vec<char> = p
            .lines()
            .flat_map(|l| {
                let mut v: Vec<char> = Vec::new();
                for (i, part) in l.split(BREAK).enumerate() {
                    if i > 0 {
                        v.push(BREAK);
                    }
                    v.extend(solid(part));
                }
                if v.last() == Some(&'-') {
                    v.pop();
                    v.push(BREAK);
                }
                v
            })
            .collect();
        let n: Vec<char> = (i + 1).to_string().chars().collect();
        if numbered && p.ends_with(&n) {
            p.truncate(p.len() - n.len());
        }
        stream.extend(p);
    }
    let lines: Vec<_> = own.iter().map(|l| pattern(l, top, solid)).collect();
    let extra: Vec<_> = added.iter().map(|l| pattern(l, 0, solid)).collect();
    let mut a = Audit {
        sentences: own.iter().map(|l| count(l)).sum(),
        ..Default::default()
    };
    // 원문의 줄과 더한 줄의 머리가 같을 수 있어 갈림길을 모두 따라간다
    let mut ways = vec![(0, 0, 0)];
    let mut been: HashSet<(usize, usize, usize)> = HashSet::new();
    while let Some((i, k, at)) = ways.pop() {
        if !been.insert((i, k, at)) {
            continue;
        }
        if i == lines.len() && k == extra.len() && at == stream.len() {
            return a;
        }
        for to in extra.get(k).map_or(vec![], |l| follow(&stream, at, l)) {
            ways.push((i, k + 1, to));
        }
        for to in lines.get(i).map_or(vec![], |l| follow(&stream, at, l)) {
            ways.push((i + 1, k, to));
        }
    }
    // 첫 글자가 나온 자리에서만 찾아 본다
    let mut starts: HashMap<char, Vec<usize>> = HashMap::new();
    for (at, c) in stream.iter().enumerate() {
        starts.entry(*c).or_default().push(at);
    }
    for (line, t) in own.iter().zip(&lines) {
        let first = match t.iter().find(|t| t.as_ref().is_none_or(|t| !t.is_empty())) {
            Some(Some(t)) => t[0],
            Some(None) => '[',
            None => continue,
        };
        let mut at = starts.get(&first).into_iter().flatten();
        if !at.any(|at| !follow(&stream, *at, t).is_empty()) {
            a.changed += count(line);
            a.examples.push(short(line));
        }
    }
    a.examples.truncate(5);
    if a.changed == 0 {
        a.changed = 1;
        a.examples
            .push("줄의 차례가 바뀌었거나 없던 글이 끼었습니다".into());
    }
    a
}

/// 결과를 다시 읽어 원문과 한 줄씩 견준다
fn audit(own: &[String], top: usize, added: &[String], result: &[String]) -> Audit {
    let mut a = Audit {
        sentences: own.iter().map(|l| count(l)).sum(),
        ..Default::default()
    };
    let chars = |l: &str| l.chars().collect::<Vec<char>>();
    let lines = |v: &[String]| -> Vec<String> {
        v.iter()
            .map(|l| seen(l))
            .filter(|l| !l.is_empty())
            .collect()
    };
    let (own, added, result) = (lines(own), lines(added), lines(result));
    let own_p: Vec<Pattern> = own.iter().map(|l| pattern(l, top, chars)).collect();
    let result_c: Vec<Vec<char>> = result.iter().map(|l| chars(l)).collect();
    let fits = |i: usize, r: usize| {
        i < own.len() && follow(&result_c[r], 0, &own_p[i]).contains(&result_c[r].len())
    };
    // 사용자의 줄과 앱이 더한 줄이 같을 수 있어, 원문의 몇째 줄까지 왔는지를 모두 따라간다
    let mut at = BTreeSet::from([0usize]);
    for (r, line) in result.iter().enumerate() {
        let mut next = BTreeSet::new();
        for i in at {
            if fits(i, r) {
                next.insert(i + 1);
            }
            if added.get(r - i) == Some(line) {
                next.insert(i);
            }
        }
        at = next;
    }
    if own.len() + added.len() == result.len() && at.contains(&own.len()) {
        return a;
    }
    // 어긋났다. 어디인지 앞에서부터 찾는다
    let mut wrong = |line: &str, n: usize| {
        a.changed += n;
        if a.examples.len() < 5 {
            a.examples.push(short(line));
        }
    };
    let (mut i, mut k) = (0, 0);
    for (r, line) in result.iter().enumerate() {
        if fits(i, r) {
            i += 1;
        } else if added.get(k) == Some(line) {
            k += 1;
        } else if let Some(to) = (i..own.len()).find(|i| fits(*i, r)) {
            // 원문의 줄이 빠졌다
            for lost in &own[i..to] {
                wrong(lost, count(lost));
            }
            i = to + 1;
        } else {
            wrong(line, 1);
        }
    }
    for lost in &own[i..] {
        wrong(lost, count(lost));
    }
    for lost in &added[k..] {
        wrong(lost, 1);
    }
    if a.changed == 0 {
        a.changed = 1;
    }
    a
}

/// 저장할 파일들: 이름과 내용
type Files = Vec<(String, Vec<u8>)>;

/// 변환할 거리. 글의 사본이라 오래 걸려도 쓰기를 막지 않는다
pub struct Job {
    text: String,
    title: String,
    format: Format,
    info: PaperInfo,
    blocks: HashMap<i64, BlockIn>,
}

/// 변환한 결과. 아직 파일로 쓰지 않았다
pub struct Made {
    pub view: ConvertView,
    format: Format,
    files: Files,
}

impl Job {
    pub fn run(&self) -> Result<Made, String> {
        let (view, files) = convert(
            &self.text,
            &self.title,
            self.format,
            &self.info,
            &self.blocks,
        )?;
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
) -> Result<(ConvertView, Files), String> {
    let title = squash(title);
    // 편집기는 홀로 있는 \r도 줄바꿈으로 본다
    let text = &text.replace("\r\n", "\n").replace('\r', "\n");
    let mut b = build(text, blocks, format);
    if title.is_empty() {
        b.blanks.insert(0, "글 제목이 비었습니다".into());
    }
    let parts = doc::parse(text);
    let top = top_number(&parts);
    let mut own = own_lines(text, &parts);
    let look = format
        .is_paper()
        .then(|| lay_out(&mut b, &mut own, text, &title, format, info));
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
            v.plain = visible_lines(&v.rich).join("\n\n");
            v.audit = audit(&own, top, &added(false, false), &visible_lines(&v.source));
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
    own: &mut Vec<String>,
    text: &str,
    title: &str,
    format: Format,
    info: &PaperInfo,
) -> paper::Front {
    let info = info.tidy();
    let abs = paper::take_abstract(&mut b.out);
    if let Some(a) = &abs {
        // 절 제목은 형식의 이름으로 바뀐다. 요약의 글은 그대로 견준다
        if let Some(i) = own.iter().position(|l| *l == squash(&a.heading)) {
            own.remove(i);
        }
        b.changes.push(format!(
            "맨 앞의 \"{}\" 절을 이 형식의 요약 자리로",
            squash(&a.heading)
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

    fn paper_path(&self) -> Result<PathBuf, String> {
        Ok(db_path(self.path())?.with_extension("paper.json"))
    }

    /// 이 글에 적어 둔 저자 정보. 없으면 빈칸
    pub fn paper_info(&self) -> Result<PaperInfo, String> {
        let path = self.paper_path()?;
        let bad = |e: String| format!("저자 정보를 읽지 못했습니다({}): {e}", path.display());
        match std::fs::read_to_string(&path) {
            Ok(s) => serde_json::from_str(&s).map_err(|e| bad(e.to_string())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(PaperInfo::default()),
            Err(e) => Err(bad(e.to_string())),
        }
    }

    /// 저자 정보를 글의 기록 옆에 둔다. 달라졌을 때만 쓴다
    pub fn save_paper_info(&self, info: &PaperInfo) -> Result<(), String> {
        if self.paper_info()? == *info {
            return Ok(());
        }
        let text = serde_json::to_string_pretty(info).map_err(|e| e.to_string())?;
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
            text,
            title: ask.title.clone(),
            format: ask.format,
            info: ask.paper.clone().unwrap_or_default(),
            blocks,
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

#[cfg(test)]
mod tests {
    use yeobaek_brain::block::{BlockSource, Image, Quote};

    use super::*;

    fn picture(as_: image::ImageFormat) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(40, 30)
            .write_to(&mut out, as_)
            .unwrap();
        out.into_inner()
    }
    fn png() -> Vec<u8> {
        picture(image::ImageFormat::Png)
    }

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
                    picture: Some(png()),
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
            let (v, files) = convert(
                BODY,
                "제목 *하나* <둘>",
                format,
                &PaperInfo::default(),
                &blocks(),
            )
            .unwrap();
            assert_eq!(
                v.audit.changed, 0,
                "{format:?} {:?}\n{}",
                v.audit.examples, v.source
            );
            assert!(v.audit.sentences >= 15);
            assert_eq!(files[0], ("image-1.png".to_string(), png()));
            assert_eq!(files.len(), 2);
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
        let (v, _) = convert(BODY, "제목", Format::Html, &PaperInfo::default(), &blocks()).unwrap();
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

    /// 표시 글자를 마구 섞은 글
    fn messy(seed: u64, rounds: usize) -> Vec<String> {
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
        let mut seed = seed;
        let mut next = |n: usize| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        (0..rounds)
            .map(|_| (0..next(24) + 1).map(|_| BITS[next(BITS.len())]).collect())
            .collect()
    }

    /// 글자 그대로 나가는가
    fn literal(texts: Vec<String>, formats: &[Format]) {
        for text in texts {
            for &format in formats {
                let (v, _) = convert(
                    &text,
                    "제목",
                    format,
                    &PaperInfo::default(),
                    &HashMap::new(),
                )
                .unwrap();
                assert_eq!(
                    v.audit.changed, 0,
                    "{format:?}\n{text:?}\n{:?}\n{}",
                    v.audit.examples, v.source
                );
            }
        }
    }

    #[test]
    fn random_markup_stays_literal_in_blogs() {
        literal(messy(7, 4000), &[Format::Html, Format::Markdown]);
    }

    #[test]
    fn random_markup_stays_literal_in_word() {
        literal(messy(8, 1000), &[Format::Docx]);
    }

    /// 이모지는 글꼴이 있는 컴퓨터에서만 된다
    #[test]
    fn random_markup_stays_literal_in_pdf() {
        let texts = messy(9, 60).iter().map(|t| t.replace('🌳', "")).collect();
        literal(texts, &[Format::Pdf]);
    }

    /// 확인이 정말로 잡는가: 결과를 일부러 망가뜨린다
    #[test]
    fn audit_catches_changes() {
        let text = "첫 문장이다. 둘째 문장이다.\n\n셋째 문단이다[1].\n\n넷째다.";
        let own = own_lines(text, &doc::parse(text));
        let good = html(&build(text, &HashMap::new(), Format::Html).out, |_| {
            String::new()
        });
        let run = |h: &str| audit(&own, 9, &[], &visible_lines(h));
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
            paper: None,
            save: false,
        };
        let go = |s: &mut Session, ask: &ConvertAsk| {
            let made = s.convert_job(ask).unwrap().run().unwrap();
            if ask.save {
                s.save_converted(made, 2).unwrap()
            } else {
                made.view
            }
        };
        assert!(go(&mut s, &ask).saved.is_none());
        assert!(!folder.join("변환").exists(), "미리보기는 쓰지 않는다");
        ask.save = true;
        go(&mut s, &ask);
        let first = folder.join("변환/블로그-마크다운/글.md");
        std::fs::write(&first, "내가 고침").unwrap();
        go(&mut s, &ask);
        assert_eq!(std::fs::read_to_string(&first).unwrap(), "내가 고침");
        let second = std::fs::read_to_string(folder.join("변환/블로그-마크다운-2/글.md")).unwrap();
        assert_eq!(second, "# 나무 이야기\n\n첫 문장이다.\n");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "첫 문장이다.\n");

        // 다른 이름의 글은 제 폴더에
        let other = folder.join("둘째.txt");
        std::fs::write(&other, "다른 글.\n").unwrap();
        let (mut s, _) = Session::open(&other).unwrap();
        assert_eq!(s.default_title(), "둘째");
        go(&mut s, &ask);
        assert!(folder.join("변환/둘째/블로그-마크다운/글.md").is_file());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn pdf_text(files: &Files) -> String {
        use yeobaek_library::extract::{Kind, extract};
        let pages = extract(Kind::Pdf, &files[0].1).unwrap();
        pages
            .into_iter()
            .map(|p| p.text)
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn paper_formats_keep_every_sentence() {
        // 이모지는 글꼴이 있는 컴퓨터에서만 되므로 뺀다. 풀어쓴 한글(맥에서 붙여 넣은 글에 흔하다)도 같은 글자다
        let nfd: String = "풀어쓴 한글이다.".nfd().collect();
        let body = format!("{nfd}\n\n{}", BODY.replace('🌳', ""));
        let (v, files) = convert(
            &body,
            "제목 *하나* <둘>",
            Format::Pdf,
            &PaperInfo::default(),
            &blocks(),
        )
        .unwrap();
        assert_eq!(
            v.audit.changed,
            0,
            "{:?}\n{}",
            v.audit.examples,
            pdf_text(&files)
        );
        assert!(files[0].1.starts_with(b"%PDF"));
        assert!(v.preview.contains("alt=\"1쪽\""));
        assert!(v.source.is_empty() && v.rich.is_empty());

        let (v, files) = convert(
            BODY,
            "제목 *하나* <둘>",
            Format::Docx,
            &PaperInfo::default(),
            &blocks(),
        )
        .unwrap();
        assert_eq!(v.audit.changed, 0, "{:?}", v.audit.examples);
        let all = docx::read_lines(&files[0].1).unwrap().join("\n");
        assert!(all.contains("그림 1") && all.contains("AI가 만든 그림 · openai/그림"));
        assert!(!all.contains("비밀 폴더") && !all.contains("모델이 지은 제목"));
    }

    #[test]
    fn stream_audit_catches_changes() {
        let own: Vec<String> = ["첫 문장이다[1, 2]. 둘째다.", "가 나", "셋째 1"]
            .map(String::from)
            .into();
        let added: Vec<String> = ["가", "•", "[1] 출처 12"].map(String::from).into();
        let run = |pages: &[&str]| {
            let pages: Vec<String> = pages.iter().map(|p| p.to_string()).collect();
            audit_stream(&own, 9, &added, &pages, true).changed
        };
        // 줄이 나뉘고 번호가 바뀌고 쪽 번호가 붙어도 같다. 쪽 번호처럼 끝나는 글도
        assert_eq!(
            run(&[
                "첫 문\n장이다[3]. 둘째다.\n가\n가 나 • 셋째 1\n1",
                "[1]출처 12\n2"
            ]),
            0
        );
        // 줄 끝에서 나뉜 낱말, 나뉜 번호
        assert_eq!(
            run(&["첫 문-\n장이다[3], [4]. 둘째다. 가 가 나 • 셋째 1 [1] 출처 12 1"]),
            0
        );
        for bad in [
            "첫 문장이다[3]. 둘쨰다. 가 가 나 • 셋째 1 [1] 출처 12 1",
            "첫 문장이다. 둘째다. 가 가 나 • 셋째 1 [1] 출처 12 1",
            "첫 문장이다[3]. 둘째다. 가 셋째 1 가 나 • [1] 출처 12 1",
            "첫 문장이다[3]. 둘째다. 가 가 나 • 셋째 1 덧붙임 [1] 출처 12 1",
            "첫 문-장이다[3]. 둘째다. 가 가 나 • 셋째 1 [1] 출처 12 1",
        ] {
            assert!(run(&[bad]) > 0, "{bad}");
        }
    }

    /// 어느 글꼴에도 없는 글자는 빈 네모가 된다. 숨기지 않고 저장을 막는다
    #[test]
    fn a_letter_no_font_has_is_reported() {
        let (v, _) = convert(
            "글자 \u{10fffd} 하나.",
            "제목",
            Format::Pdf,
            &PaperInfo::default(),
            &HashMap::new(),
        )
        .unwrap();
        assert!(v.audit.changed > 0);
        assert!(v.audit.examples[0].contains("글꼴에 없어"));
    }

    #[test]
    fn webp_becomes_png_for_word() {
        let mut b = blocks();
        b.get_mut(&2).unwrap().picture = Some(picture(image::ImageFormat::WebP));
        let (_, files) = convert(
            "[[블록 2]]",
            "제목",
            Format::Docx,
            &PaperInfo::default(),
            &b,
        )
        .unwrap();
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(&files[0].1)).unwrap();
        assert!(z.by_name("word/media/image-1.png").is_ok());
        assert_eq!(
            convert("[[블록 2]]", "제목", Format::Pdf, &PaperInfo::default(), &b)
                .unwrap()
                .0
                .audit
                .changed,
            0
        );
    }

    const PAPERS: [Format; 3] = [Format::Acm, Format::Ieee, Format::Kcc];

    fn info() -> PaperInfo {
        let who = |name: &str, en: &str, org: &str, org_en: &str, mail: &str| paper::Author {
            name: name.into(),
            name_en: en.into(),
            org: org.into(),
            org_en: org_en.into(),
            email: mail.into(),
        };
        PaperInfo {
            blind: false,
            title_en: "Shade \"and\" *Heat*".into(),
            authors: vec![
                who(
                    "홍길동°",
                    "Gildong Hong",
                    "여백대학교",
                    "Yeobaek University",
                    "hong@a.example",
                ),
                who("김나무", "Namu Kim", "여백대학교", "Yeobaek University", ""),
                who("이그늘", "", "그늘연구소", "Shade Lab", "lee@b.example"),
                who("박넷째", "Net Park", "", "", ""),
            ],
            keywords: "shade,  urban heat ,, trees".into(),
        }
    }

    fn paper_body() -> String {
        format!(
            "# 초록\n\n그늘을 쟀다[1]. 둘째 줄.\n\n요약의 둘째 문단이다.\n\n{}\n\n# 감사의 글\n\n고맙다.",
            BODY.replace('🌳', "")
        )
    }

    #[test]
    fn conference_formats_keep_every_sentence() {
        for f in PAPERS {
            for blind in [false, true] {
                let info = PaperInfo { blind, ..info() };
                let (v, files) =
                    convert(&paper_body(), "제목 *하나*", f, &info, &blocks()).unwrap();
                let read = pdf_text(&files);
                assert_eq!(v.audit.changed, 0, "{f:?} {:?}\n{read}", v.audit.examples);
                let solid: String = read.split_whitespace().collect();
                for who in ["Gildong", "hong@a.example", "ShadeLab"] {
                    assert_eq!(solid.contains(who), !blind, "{f:?} {blind} {who}");
                }
                // 파일의 정보 칸에도 저자가 없다
                let raw = String::from_utf8_lossy(&files[0].1);
                assert!(!raw.contains("/Author"));
                assert!(!solid.contains("초록"), "형식의 이름으로 바뀐다");
            }
        }
    }

    /// 긴 영문은 줄 끝에서 낱말이 나뉜다. 그래도 같은 문장으로 읽는다
    #[test]
    fn hyphenated_english_is_the_same_sentence() {
        let long = "Internationalization considerations notwithstanding, state-of-the-art characterization methodologies underrepresent heterogeneous microclimatic neighborhoods [1]. ".repeat(12);
        let body = format!(
            "# Abstract\n\n{long}\n\n# Introduction\n\n{long}\n\n[1] A, https://a.example/1"
        );
        for f in PAPERS {
            let (v, files) = convert(&body, "T", f, &info(), &HashMap::new()).unwrap();
            assert_eq!(
                v.audit.changed,
                0,
                "{f:?} {:?}\n{}",
                v.audit.examples,
                pdf_text(&files)
            );
        }
    }

    #[test]
    fn section_numbers_follow_the_format_unless_written_by_hand() {
        let numbers = |text: &str, f: Format| -> Vec<(usize, String)> {
            let mut b = build(text, &HashMap::new(), f);
            paper::number_headings(&mut b.out, f);
            b.out
                .iter()
                .filter_map(|o| match o {
                    Out::Heading(l, n, _) => Some((*l, n.clone())),
                    _ => None,
                })
                .collect()
        };
        let text = "# 가\n## 나\n## 다\n### 라\n# 마\n# 감사의 글";
        let of = |f| {
            numbers(text, f)
                .into_iter()
                .map(|x| x.1)
                .collect::<Vec<_>>()
        };
        assert_eq!(of(Format::Ieee), ["I.", "A.", "B.", "1)", "II.", ""]);
        assert_eq!(of(Format::Kcc), ["1.", "1.1", "1.2", "1.2.1", "2.", ""]);
        assert_eq!(of(Format::Acm), ["1", "1.1", "1.2", "1.2.1", "2", ""]);
        assert!(
            numbers("# 1. 서론\n# 결론", Format::Kcc)
                .iter()
                .all(|x| x.1.is_empty())
        );
        assert_eq!(
            numbers("## 가\n### 나", Format::Kcc),
            [(1, "1.".into()), (2, "1.1".into())]
        );
    }

    #[test]
    fn missing_parts_are_listed() {
        let (v, _) = convert(
            "홍길동이 썼다.",
            "제목",
            Format::Kcc,
            &PaperInfo::default(),
            &HashMap::new(),
        )
        .unwrap();
        let all = v.blanks.join("\n");
        for t in [
            "요약이 없습니다",
            "저자가 비었습니다",
            "영문 제목",
            "참고문헌이 없습니다",
            "지금 1쪽",
        ] {
            assert!(all.contains(t), "{t}\n{all}");
        }
        let blind = PaperInfo {
            authors: vec![paper::Author {
                name: "홍길동".into(),
                ..Default::default()
            }],
            blind: true,
            ..Default::default()
        };
        let (v, _) = convert(
            "홍길동이 썼다.",
            "제목",
            Format::Kcc,
            &blind,
            &HashMap::new(),
        )
        .unwrap();
        assert!(
            v.before
                .iter()
                .any(|b| b.contains("본문에 저자 정보가 있습니다: 홍길동"))
        );
        assert!(
            v.blanks
                .iter()
                .any(|b| b == "저자 1: 소속, 영문 이름, 영문 소속, 이메일")
        );
    }

    #[test]
    fn author_info_is_kept_beside_the_doc() {
        let dir = std::env::temp_dir().join(format!("yeobaek-paper-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("본문.txt");
        std::fs::write(&path, "글.\n").unwrap();
        let (s, _) = Session::open(&path).unwrap();
        assert_eq!(s.paper_info().unwrap(), PaperInfo::default());
        s.save_paper_info(&info()).unwrap();
        assert_eq!(s.paper_info().unwrap(), info());
        assert!(dir.join(".yeobaek/본문.txt.paper.json").is_file());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn random_markup_stays_literal_in_papers() {
        let texts: Vec<String> = messy(10, 25).iter().map(|t| t.replace('🌳', "")).collect();
        literal(texts, &PAPERS);
    }

    const EVERY: [Format; 7] = [
        Format::Html,
        Format::Markdown,
        Format::Pdf,
        Format::Docx,
        Format::Acm,
        Format::Ieee,
        Format::Kcc,
    ];

    fn made(text: &str, f: Format) -> ConvertView {
        convert(text, "제목", f, &info(), &blocks()).unwrap().0
    }

    #[test]
    fn no_source_is_dropped_or_pointed_elsewhere() {
        let two = "첫 주장[1]. 둘째 주장[2].\n\n[1] 위키백과, https://ko.wikipedia.org/wiki/한국\n[2] 위키백과, https://ko.wikipedia.org/wiki/일본";
        let page = "첫 주장[1]. 둘째 주장[2].\n\n[1] 가, 12쪽, https://a.kr/x\n[2] 나, 90쪽, https://a.kr/x";
        for t in [two, page] {
            for f in EVERY {
                assert_eq!(made(t, f).audit.changed, 0, "{f:?}");
            }
            let h = made(t, Format::Html).source;
            assert!(h.contains("둘째 주장[2]"));
            assert_eq!(h.matches("<li>").count(), 2, "{h}");
        }
        assert!(
            made(two, Format::Html)
                .source
                .contains("href=\"https://ko.wikipedia.org/wiki/일본\"")
        );
        // 써줘가 같은 줄을 두 목록에 넣은 것은 여전히 하나로
        let same = "가[1].\n\n[1] 에이, https://a.kr/1\n\n나[1].\n\n[1] 에이, https://a.kr/1";
        assert_eq!(made(same, Format::Html).source.matches("<li>").count(), 1);
    }

    #[test]
    fn brackets_without_a_source_stay_as_written() {
        let raw = "사업 기간은 [2019-2023]이고 값은 [1,000]원, 요원 [007], 온도 [+5]도다.";
        let listed =
            format!("{raw} 근거다[2].\n\n[1] 에이, https://a.kr/1\n[2] 비, https://a.kr/2");
        for f in EVERY {
            for t in [raw, listed.as_str()] {
                assert_eq!(made(t, f).audit.changed, 0, "{f:?}");
            }
        }
        for f in [Format::Html, Format::Markdown] {
            let s = made(&listed, f).source.replace('\\', "");
            assert!(s.contains(raw), "{s}");
        }
        // 검사도 이런 대괄호를 봐주지 않는다
        let own = own_lines(&listed, &doc::parse(&listed));
        let bad = [own[0].replace("[2019-2023]", "[2019, 2020]")];
        assert_ne!(audit(&own, 2, &[], &bad).changed, 0);
    }

    #[test]
    fn half_known_citations_do_not_change_meaning() {
        // 목록이 하나면 번호를 그대로 둔다
        let one = "가[2]. 나[1, 9].\n\n[1] 에이, https://a.kr/1\n[2] 비, https://a.kr/2";
        let v = made(one, Format::Html);
        assert_eq!(v.audit.changed, 0);
        assert!(v.source.contains("가[2]. 나[1, 9]."));
        assert!(v.source.find("에이").unwrap() < v.source.find("비,").unwrap());
        // 여럿이면 이을 수 없으니 잠그고 어디인지 알린다
        let many = format!("{one}\n\n다[1].\n\n[1] 씨, https://a.kr/3");
        for f in EVERY {
            let a = made(&many, f).audit;
            assert_eq!(a.changed, 1);
            assert!(a.examples[0].starts_with("[1, 9]"), "{:?}", a.examples);
        }
    }

    #[test]
    fn ordinary_texts_are_not_blocked() {
        let hyphen = "different configurations surfaces fluctuate significantly; official first-floor state-of-the-art measurements. ".repeat(12);
        for (name, t) in [
            ("하이픈", hyphen.as_str()),
            (
                "이어 붙은 글자",
                "The office affirmed efficient flows, fjord ffl. ﬁne ﬂow",
            ),
            (
                "0으로 시작하는 번호",
                "가[01].\n\n[01] 에이, https://a.kr/1\n[02] 비, https://a.kr/2",
            ),
            (
                "캡션과 같은 줄",
                "[[블록 1]]\n\n표 1. 그늘과 햇볕의 기온\n\n27.1\n\n끝",
            ),
            ("홀로 있는 줄바꿈", "가나다.\r# 라마.\r\n바사."),
            ("풀어쓴 글자", "cafe\u{301} 나무"),
        ] {
            for f in EVERY {
                let a = made(t, f).audit;
                assert_eq!(a.changed, 0, "{name} {f:?} {:?}", a.examples);
            }
        }
        for t in ["C #", "##", "a\\#"] {
            let (v, _) = convert("가", t, Format::Markdown, &info(), &blocks()).unwrap();
            assert_eq!(v.audit.changed, 0, "{t}");
        }
    }

    #[test]
    fn a_failed_check_is_quick() {
        let own: Vec<String> = (0..60)
            .flat_map(|_| ["\u{200b}".into(), "항목".into(), "글.".into()])
            .chain(["없는 글".into()])
            .collect();
        let added = vec!["•".to_string(); 60];
        let page = ["• 항목 글. ".repeat(60)];
        let t = std::time::Instant::now();
        assert_ne!(audit_stream(&own, 0, &added, &page, false).changed, 0);
        assert!(t.elapsed().as_secs() < 5);
    }

    #[test]
    fn numbers_that_start_a_heading() {
        let h = |t: &str| {
            made(t, Format::Acm)
                .changes
                .iter()
                .any(|c| c.contains("앞에 번호를"))
        };
        assert!(h("# 3 가지 이유\n\n가\n\n# 결론\n\n나"));
        assert!(!h("# 1 서론\n\n가\n\n# 2 결론\n\n나"));
        assert!(!h("# 1. 서론\n\n가\n\n# 결론\n\n나"));
    }

    #[test]
    fn blind_check_finds_marked_names_and_places() {
        let who = PaperInfo {
            blind: true,
            authors: vec![paper::Author {
                name: "홍길동°".into(),
                org: "여백대학교".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let (v, _) = convert(
            "홍길동은 여백대학교에서 쟀다.",
            "제목",
            Format::Kcc,
            &who,
            &blocks(),
        )
        .unwrap();
        for w in ["홍길동", "여백대학교"] {
            assert!(
                v.before.iter().any(|b| b.ends_with(&format!(": {w}"))),
                "{:?}",
                v.before
            );
        }
    }
}
