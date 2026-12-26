//! 본문 뽑기: 자료 파일에서 글자와 수치를 뽑는다. 쪽(PDF)을 함께 남겨 결과에 출처를 붙인다.
//!
//! - TXT, MD: 그대로. 글자는 [`crate::decode`]로 푼다(UTF-8, UTF-16, 옛 한글 인코딩). CSV, HTML도 같다
//! - CSV, TSV: 그대로(수치를 바꾸지 않는다)
//! - HTML: 태그, 스크립트, 스타일을 빼고 글자만. 흔한 문자 참조를 푼다
//! - PDF: 쪽마다(`pdf-extract`). 그림으로 된 쪽(스캔)은 글자가 없다
//! - DOCX: `word/document.xml`의 글자(문단마다 줄바꿈)
//!
//! 모르는 형식은 건너뛴다(그림, 데이터 파일은 원본으로만 둔다).

use std::io::Read;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

use crate::decode;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Text,
    Csv,
    Html,
    Pdf,
    Docx,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Text => "text",
            Kind::Csv => "csv",
            Kind::Html => "html",
            Kind::Pdf => "pdf",
            Kind::Docx => "docx",
        }
    }
}

/// 확장자로 형식을 본다
pub fn kind_of(path: &Path) -> Option<Kind> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "txt" | "md" | "markdown" => Kind::Text,
        "csv" | "tsv" => Kind::Csv,
        "html" | "htm" => Kind::Html,
        "pdf" => Kind::Pdf,
        "docx" => Kind::Docx,
        _ => return None,
    })
}

/// 쪽 하나(PDF가 아니면 쪽 번호 없음)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    pub page: Option<u32>,
    pub text: String,
}

/// 파일 내용에서 글자를 뽑는다
pub fn extract(kind: Kind, bytes: &[u8]) -> Result<Vec<Page>, String> {
    let whole = |text: String| vec![Page { page: None, text }];
    Ok(match kind {
        Kind::Text | Kind::Csv => whole(decode::material(bytes)?),
        Kind::Html => whole(html_text(&decode::material(bytes)?)),
        Kind::Docx => whole(docx_text(bytes)?),
        Kind::Pdf => pdf_pages(bytes)?,
    })
}

fn pdf_pages(bytes: &[u8]) -> Result<Vec<Page>, String> {
    // 깨진 PDF에서 라이브러리가 panic하는 일이 있다. 자료 하나 때문에 색인이 멈추지 않게 막는다
    let bytes = bytes.to_vec();
    let pages =
        std::panic::catch_unwind(move || pdf_extract::extract_text_from_mem_by_pages(&bytes))
            .map_err(|_| "PDF를 읽지 못했습니다(형식이 깨졌을 수 있습니다)".to_string())?
            .map_err(|e| format!("PDF를 읽지 못했습니다: {e}"))?;
    Ok(pages
        .into_iter()
        .enumerate()
        .map(|(i, text)| Page {
            page: Some(i as u32 + 1),
            text,
        })
        .collect())
}

static DROP_BLOCKS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?is)<(script|style|noscript|template)\b.*?</(script|style|noscript|template)\s*>|<!--.*?-->")
        .expect("규칙")
});
static BREAKS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)<(br|/p|/div|/li|/tr|/h[1-6]|/section|/article|/blockquote|/pre)\b[^>]*>")
        .expect("규칙")
});
static TAGS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<[^>]*>").expect("규칙"));
static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[ \t\r\f]+").expect("규칙"));
static BLANKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n\s*\n\s*(\n\s*)+").expect("규칙"));

fn html_text(html: &str) -> String {
    let t = DROP_BLOCKS.replace_all(html, " ");
    let t = BREAKS.replace_all(&t, "\n\n");
    let t = TAGS.replace_all(&t, " ");
    let t = unescape(&t);
    let t = SPACES.replace_all(&t, " ");
    let t: Vec<&str> = t.lines().map(str::trim).collect();
    BLANKS.replace_all(t.join("\n").trim(), "\n\n").into_owned()
}

static ENTITY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"&(#x[0-9a-fA-F]+|#[0-9]+|[a-zA-Z]+);").expect("규칙"));

fn unescape(s: &str) -> String {
    ENTITY
        .replace_all(s, |c: &regex::Captures| {
            let e = &c[1];
            let ch = if let Some(h) = e.strip_prefix("#x").or_else(|| e.strip_prefix("#X")) {
                u32::from_str_radix(h, 16).ok().and_then(char::from_u32)
            } else if let Some(d) = e.strip_prefix('#') {
                d.parse().ok().and_then(char::from_u32)
            } else {
                match e {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    "nbsp" => Some(' '),
                    "middot" => Some('·'),
                    "hellip" => Some('…'),
                    "ndash" => Some('–'),
                    "mdash" => Some('—'),
                    _ => None,
                }
            };
            ch.map(String::from).unwrap_or_else(|| c[0].to_string())
        })
        .into_owned()
}

static W_PARA_END: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"</w:p>").expect("규칙"));
static W_TAB_BR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<w:(tab|br)\b[^>]*/>").expect("규칙"));

fn docx_text(bytes: &[u8]) -> Result<String, String> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|e| format!("DOCX를 열지 못했습니다: {e}"))?;
    let mut xml = String::new();
    zip.by_name("word/document.xml")
        .map_err(|_| "DOCX에 본문(word/document.xml)이 없습니다".to_string())?
        .read_to_string(&mut xml)
        .map_err(|e| format!("DOCX를 읽지 못했습니다: {e}"))?;
    let t = W_PARA_END.replace_all(&xml, "\n");
    let t = W_TAB_BR.replace_all(&t, " ");
    let t = TAGS.replace_all(&t, "");
    Ok(unescape(&t)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n"))
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::Write;

    use super::*;

    /// 쪽마다 한 줄씩 적힌 작은 PDF(글꼴 Helvetica, 글자는 ASCII)
    pub(crate) fn tiny_pdf(pages: &[&str]) -> Vec<u8> {
        let n = pages.len();
        let mut objs: Vec<String> = Vec::new();
        objs.push("<< /Type /Catalog /Pages 2 0 R >>".into());
        let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", 4 + 2 * i)).collect();
        objs.push(format!(
            "<< /Type /Pages /Kids [{}] /Count {n} >>",
            kids.join(" ")
        ));
        objs.push(
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"
                .into(),
        );
        for (i, text) in pages.iter().enumerate() {
            objs.push(format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>",
                5 + 2 * i
            ));
            let stream = format!("BT /F1 12 Tf 20 100 Td ({text}) Tj ET");
            objs.push(format!(
                "<< /Length {} >>\nstream\n{stream}\nendstream",
                stream.len()
            ));
        }
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (i, o) in objs.iter().enumerate() {
            offsets.push(out.len());
            write!(out, "{} 0 obj\n{o}\nendobj\n", i + 1).unwrap();
        }
        let xref = out.len();
        write!(out, "xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).unwrap();
        for off in offsets {
            writeln!(out, "{off:010} 00000 n ").unwrap();
        }
        write!(
            out,
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objs.len() + 1
        )
        .unwrap();
        out
    }

    pub(crate) fn tiny_docx(paragraphs: &[&str]) -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            let opt = zip::write::SimpleFileOptions::default();
            z.start_file("word/document.xml", opt).unwrap();
            let body: String = paragraphs
                .iter()
                .map(|p| format!("<w:p><w:r><w:t xml:space=\"preserve\">{p}</w:t></w:r></w:p>"))
                .collect();
            write!(
                z,
                "<?xml version=\"1.0\"?><w:document><w:body>{body}</w:body></w:document>"
            )
            .unwrap();
            z.finish().unwrap();
        }
        buf.into_inner()
    }

    #[test]
    fn kinds_by_extension() {
        assert_eq!(kind_of(Path::new("a/논문.PDF")), Some(Kind::Pdf));
        assert_eq!(kind_of(Path::new("표.tsv")), Some(Kind::Csv));
        assert_eq!(kind_of(Path::new("그림.png")), None);
        assert_eq!(kind_of(Path::new("확장자없음")), None);
    }

    #[test]
    fn pdf_keeps_pages() {
        let pages = extract(
            Kind::Pdf,
            &tiny_pdf(&["Lost in the middle", "Position bias 2023"]),
        )
        .unwrap();
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[1].page, Some(2));
        assert!(
            pages[0].text.contains("Lost in the middle"),
            "{:?}",
            pages[0].text
        );
        assert!(pages[1].text.contains("2023"), "{:?}", pages[1].text);
        assert!(extract(Kind::Pdf, b"not a pdf").is_err());
    }

    #[test]
    fn docx_and_html_become_plain_text() {
        let d = extract(Kind::Docx, &tiny_docx(&["첫 문단 &amp; 표", "둘째 문단"])).unwrap();
        assert_eq!(d[0].text, "첫 문단 & 표\n둘째 문단");
        assert!(extract(Kind::Docx, b"not a zip").is_err());

        let html = "<html><head><style>p{}</style><script>alert(1)</script></head><body><h1>제목</h1><p>위치&nbsp;인코딩 &lt;중요&gt;</p><!-- 주석 --><p>둘째<br>줄 &#xD55C;</p></body></html>";
        let h = extract(Kind::Html, html.as_bytes()).unwrap();
        assert_eq!(h[0].text, "제목\n\n위치 인코딩 <중요>\n\n둘째\n\n줄 한");
    }
}
