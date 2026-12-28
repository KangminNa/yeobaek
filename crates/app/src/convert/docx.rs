//! Word 문서로(11-5). DOCX는 XML을 묶은 zip이라 필요한 조각만 직접 쓴다.
//!
//! 제목·본문·목록·캡션을 Word의 스타일로 넣어, 받은 사람이 스타일만 바꿔 모양을 고칠 수 있다.
//! 만든 사람 이름은 넣지 않는다.

use std::io::{Cursor, Read, Write};

use super::audit::unescape;
use super::html::cite_text;
use super::{Figure, Inline, Out, Pic};
use yeobaek_core::doc::{self, Span};
use yeobaek_core::text::one_line;

const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
const W: &str = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
/// 1mm는 36000 EMU
const EMU: f64 = 36000.0;

fn esc(s: &str) -> String {
    s.chars()
        // 세로 탭처럼 낱말을 가르는 제어 글자는 빈칸으로 남긴다
        .map(|c| {
            if c.is_control() && c.is_whitespace() && c != '\t' {
                ' '
            } else {
                c
            }
        })
        // XML 1.0에 넣을 수 없는 글자. 하나만 있어도 Word가 파일을 열지 못한다
        .filter(|c| !(c.is_control() && *c != '\t') && !matches!(c, '\u{fffe}' | '\u{ffff}'))
        .fold(String::new(), |mut o, c| {
            match c {
                '&' => o.push_str("&amp;"),
                '<' => o.push_str("&lt;"),
                '>' => o.push_str("&gt;"),
                '"' => o.push_str("&quot;"),
                c => o.push(c),
            }
            o
        })
}

/// 고리로 걸 주소. Word는 잘못된 주소가 하나만 있어도 파일이 깨졌다고 하므로 안전한 꼴로 바꾸고, 안 되면 글로만 둔다
fn target(u: &str) -> Option<String> {
    let b = u.as_bytes();
    let mut out = String::new();
    for (i, c) in b.iter().enumerate() {
        let hex = |n: usize| b.get(i + n).is_some_and(u8::is_ascii_hexdigit);
        if !c.is_ascii() || b"\\^{}|".contains(c) || (*c == b'%' && !(hex(1) && hex(2))) {
            out.push_str(&format!("%{c:02X}"));
        } else {
            out.push(*c as char);
        }
    }
    let host = out.split_once("://")?.1.split(['/', '?', '#']).next()?;
    let ok = host.starts_with(|c: char| c.is_ascii_alphanumeric())
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ".-_:".contains(c))
        && host
            .split_once(':')
            .is_none_or(|(_, p)| p.parse::<u16>().is_ok());
    // 조각 표시(#)는 하나만 된다
    (ok && out.len() < 2000 && out.matches('#').count() < 2).then_some(out)
}

#[derive(Default)]
struct Body {
    xml: String,
    links: Vec<String>,
}

fn run(t: &str) -> String {
    run_as("", t)
}

/// `look`는 글자 모양(`w:rPr` 안의 것, 스타일이 먼저)
fn run_as(look: &str, t: &str) -> String {
    let look = if look.is_empty() {
        String::new()
    } else {
        format!("<w:rPr>{look}</w:rPr>")
    };
    format!(
        "<w:r>{look}<w:t xml:space=\"preserve\">{}</w:t></w:r>",
        esc(t).replace('\t', " ")
    )
}

fn bold_look(on: bool) -> &'static str {
    if on { "<w:b/>" } else { "" }
}

/// 글 속의 코드
fn code_look(bold: &str) -> String {
    format!("<w:rStyle w:val=\"InlineCode\"/>{bold}")
}

/// 빈칸과 탭, 줄을 그대로
fn code_runs(code: &str) -> String {
    let line = |l: &str| {
        let parts: Vec<String> = l
            .split('\t')
            .map(|p| format!("<w:t xml:space=\"preserve\">{}</w:t>", esc(p)))
            .collect();
        format!("<w:r>{}</w:r>", parts.join("<w:tab/>"))
    };
    let lines: Vec<String> = code.split('\n').map(line).collect();
    lines.join("<w:r><w:br/></w:r>")
}

impl Body {
    fn link(&mut self, bold: &str, text: &str, u: &str) -> String {
        let Some(t) = target(u) else {
            return run_as(bold, text);
        };
        self.links.push(t);
        format!(
            "<w:hyperlink r:id=\"link{}\"><w:r><w:rPr><w:rStyle w:val=\"Hyperlink\"/>{bold}</w:rPr><w:t xml:space=\"preserve\">{}</w:t></w:r></w:hyperlink>",
            self.links.len(),
            esc(text)
        )
    }

    fn line(&mut self, l: &[Inline]) -> String {
        let mut bold = "";
        l.iter()
            .map(|i| match i {
                Inline::Text(t) => run_as(bold, t),
                Inline::Url(u) => self.link(bold, u, u),
                Inline::Link(t, u) => self.link(bold, t, u),
                Inline::Cite(n) => run_as(bold, &cite_text(n)),
                Inline::Code(t) => run_as(&code_look(bold), t),
                Inline::Bold(on) => {
                    bold = bold_look(*on);
                    String::new()
                }
            })
            .collect()
    }

    fn linked(&mut self, s: &str) -> String {
        let mut bold = "";
        doc::spans(s)
            .into_iter()
            .map(|x| match x {
                Span::Url(u) => self.link(bold, &u, &u),
                Span::Link(t, u) => self.link(bold, &t, &u),
                Span::Text(t) => run_as(bold, &t),
                Span::Cite(raw, _) => run_as(bold, &raw),
                Span::Code(t) => run_as(&code_look(bold), &t),
                Span::Bold(on) => {
                    bold = bold_look(on);
                    String::new()
                }
            })
            .collect()
    }

    /// 문단 하나. `next`면 다음 문단과 한 쪽에 둔다
    fn para(&mut self, style: &str, runs: &str, next: bool) {
        let style = if style.is_empty() {
            String::new()
        } else {
            format!("<w:pStyle w:val=\"{style}\"/>")
        };
        let next = if next { "<w:keepNext/>" } else { "" };
        self.xml
            .push_str(&format!("<w:p><w:pPr>{style}{next}</w:pPr>{runs}</w:p>\n"));
    }

    fn figure(&mut self, f: &Figure, pics: &[Pic]) {
        let after = |rest: &[&Option<String>]| rest.iter().any(|x| x.is_some());
        if let Some(p) = f.picture {
            let d = drawing(p, &pics[p], &f.alt);
            self.para("Picture", &d, after(&[&f.caption, &f.source]));
        }
        if let Some((cols, rows)) = &f.table {
            let n = super::width(cols, rows);
            let mut t = String::from(
                "<w:tbl><w:tblPr><w:tblStyle w:val=\"PlainTable\"/><w:tblW w:w=\"0\" w:type=\"auto\"/><w:tblLook w:val=\"0020\" w:firstRow=\"1\" w:lastRow=\"0\" w:firstColumn=\"0\" w:lastColumn=\"0\" w:noHBand=\"1\" w:noVBand=\"1\"/></w:tblPr><w:tblGrid>",
            );
            for _ in 0..n {
                t.push_str(&format!("<w:gridCol w:w=\"{}\"/>", 9070 / n));
            }
            t.push_str("</w:tblGrid>");
            // 짧은 표만 캡션까지 한 쪽에 묶는다. 긴 표를 묶으면 통째로 다음 쪽으로 밀린다
            let (short, last) = (rows.len() <= 15, rows.len());
            for (i, r) in std::iter::once(cols).chain(rows).enumerate() {
                let head = if i == 0 { "<w:tblHeader/>" } else { "" };
                t.push_str(&format!("<w:tr><w:trPr><w:cantSplit/>{head}</w:trPr>"));
                let next = if short || i == 0 || i == last {
                    "<w:keepNext/>"
                } else {
                    ""
                };
                for c in 0..n {
                    t.push_str(&format!(
                        "<w:tc><w:tcPr><w:tcW w:w=\"0\" w:type=\"auto\"/></w:tcPr><w:p><w:pPr><w:pStyle w:val=\"TableText\"/>{next}</w:pPr>{}</w:p></w:tc>",
                        run(&one_line(r.get(c).map_or("", |c| c)))
                    ));
                }
                t.push_str("</w:tr>");
            }
            t.push_str("</w:tbl>\n");
            self.xml.push_str(&t);
            if !after(&[&f.caption, &f.source]) {
                // 표가 잇달면 Word가 하나로 붙인다
                self.para("Caption", "", false);
            }
        }
        if let Some(q) = &f.quote {
            self.para("Quote", &run(q), after(&[&f.caption, &f.source]));
        }
        if let Some(c) = &f.caption {
            self.para("Caption", &run(c), f.source.is_some());
        }
        if let Some(s) = &f.source {
            let s = self.linked(s);
            self.para("Source", &s, false);
        }
    }
}

fn drawing(i: usize, p: &Pic, alt: &str) -> String {
    let (w, h) = p.size_mm(160.0);
    let (w, h) = ((w * EMU) as u64, (h * EMU) as u64);
    let (n, alt) = (i + 1, esc(alt));
    format!(
        "<w:r><w:drawing><wp:inline xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\" distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\"><wp:extent cx=\"{w}\" cy=\"{h}\"/><wp:docPr id=\"{n}\" name=\"image-{n}\" descr=\"{alt}\"/><a:graphic xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:pic xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:nvPicPr><pic:cNvPr id=\"{n}\" name=\"image-{n}\"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed=\"pic{n}\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{w}\" cy=\"{h}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"
    )
}

fn styles() -> String {
    // 이름이 영어인 것은 Word의 붙박이 스타일이다. 한글 Word에서는 "제목 1"처럼 보인다
    let style = |id: &str, name: &str, ppr: &str, rpr: &str| {
        format!(
            "<w:style w:type=\"paragraph\" w:styleId=\"{id}\"><w:name w:val=\"{name}\"/><w:basedOn w:val=\"Normal\"/><w:qFormat/><w:pPr>{ppr}</w:pPr><w:rPr>{rpr}</w:rPr></w:style>\n"
        )
    };
    let size = |n: u32| format!("<w:sz w:val=\"{n}\"/><w:szCs w:val=\"{n}\"/>");
    let head = |level: u32, sz: u32| {
        style(
            &format!("Heading{}", level + 1),
            &format!("heading {}", level + 1),
            &format!(
                "<w:keepNext/><w:spacing w:before=\"360\" w:after=\"120\"/><w:outlineLvl w:val=\"{level}\"/>"
            ),
            &format!("<w:b/>{}", size(sz)),
        )
    };
    format!(
        "{HEAD}<w:styles {W}><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii=\"Malgun Gothic\" w:hAnsi=\"Malgun Gothic\" w:eastAsia=\"Malgun Gothic\" w:cs=\"Malgun Gothic\"/><w:sz w:val=\"22\"/><w:szCs w:val=\"22\"/><w:lang w:val=\"en-US\" w:eastAsia=\"ko-KR\"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after=\"200\" w:line=\"336\" w:lineRule=\"auto\"/></w:pPr></w:pPrDefault></w:docDefaults>\n\
        <w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/><w:qFormat/></w:style>\n\
        <w:style w:type=\"table\" w:default=\"1\" w:styleId=\"TableNormal\"><w:name w:val=\"Normal Table\"/><w:tblPr><w:tblInd w:w=\"0\" w:type=\"dxa\"/><w:tblCellMar><w:top w:w=\"0\" w:type=\"dxa\"/><w:left w:w=\"108\" w:type=\"dxa\"/><w:bottom w:w=\"0\" w:type=\"dxa\"/><w:right w:w=\"108\" w:type=\"dxa\"/></w:tblCellMar></w:tblPr></w:style>\n\
        <w:style w:type=\"table\" w:customStyle=\"1\" w:styleId=\"PlainTable\"><w:name w:val=\"여백 표\"/><w:basedOn w:val=\"TableNormal\"/><w:tblPr><w:tblBorders><w:bottom w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"auto\"/></w:tblBorders></w:tblPr><w:tblStylePr w:type=\"firstRow\"><w:rPr><w:b/></w:rPr><w:tcPr><w:tcBorders><w:bottom w:val=\"single\" w:sz=\"6\" w:space=\"0\" w:color=\"auto\"/></w:tcBorders></w:tcPr></w:tblStylePr></w:style>\n\
        <w:style w:type=\"character\" w:styleId=\"Hyperlink\"><w:name w:val=\"Hyperlink\"/><w:rPr><w:color w:val=\"0563C1\"/><w:u w:val=\"single\"/></w:rPr></w:style>\n\
        <w:style w:type=\"character\" w:customStyle=\"1\" w:styleId=\"InlineCode\"><w:name w:val=\"여백 글 속 코드\"/><w:rPr><w:rFonts w:ascii=\"Consolas\" w:hAnsi=\"Consolas\" w:cs=\"Consolas\"/><w:noProof/></w:rPr></w:style>\n\
        {}{}{}{}{}{}{}{}{}{}{}{}{}</w:styles>",
        style(
            "Title",
            "Title",
            "<w:spacing w:after=\"360\"/>",
            &format!("<w:b/>{}", size(38))
        ),
        head(0, 28),
        head(1, 25),
        head(2, 22),
        style(
            "ListBullet",
            "List Bullet",
            "<w:numPr><w:numId w:val=\"1\"/></w:numPr><w:spacing w:after=\"60\"/><w:ind w:left=\"425\" w:hanging=\"283\"/>",
            ""
        ),
        style(
            "Picture",
            "여백 그림",
            "<w:spacing w:before=\"240\" w:after=\"80\" w:line=\"240\" w:lineRule=\"auto\"/>",
            ""
        ),
        style(
            "Caption",
            "caption",
            "<w:spacing w:before=\"80\" w:after=\"80\"/>",
            &size(19)
        ),
        style(
            "Source",
            "여백 출처",
            "<w:spacing w:after=\"240\"/>",
            &size(17)
        ),
        style(
            "Quote",
            "Quote",
            "<w:pBdr><w:left w:val=\"single\" w:sz=\"12\" w:space=\"10\" w:color=\"auto\"/></w:pBdr><w:spacing w:before=\"240\" w:after=\"80\"/><w:ind w:left=\"283\"/>",
            ""
        ),
        style(
            "QuoteText",
            "여백 인용문",
            "<w:pBdr><w:left w:val=\"single\" w:sz=\"12\" w:space=\"10\" w:color=\"auto\"/></w:pBdr><w:ind w:left=\"283\"/>",
            ""
        ),
        style(
            "Code",
            "여백 코드",
            &format!(
                "<w:pBdr>{}</w:pBdr><w:spacing w:before=\"240\" w:after=\"240\" w:line=\"264\" w:lineRule=\"auto\"/><w:ind w:left=\"120\" w:right=\"120\"/>",
                ["top", "left", "bottom", "right"]
                    .map(|s| format!(
                        "<w:{s} w:val=\"single\" w:sz=\"4\" w:space=\"6\" w:color=\"BFBFBF\"/>"
                    ))
                    .concat()
            ),
            &format!(
                "<w:rFonts w:ascii=\"Consolas\" w:hAnsi=\"Consolas\" w:cs=\"Consolas\"/><w:noProof/>{}",
                size(18)
            )
        ),
        style(
            "TableText",
            "여백 표 글",
            "<w:spacing w:before=\"60\" w:after=\"60\" w:line=\"240\" w:lineRule=\"auto\"/>",
            &size(20)
        ),
        style(
            "Bibliography",
            "Bibliography",
            "<w:spacing w:after=\"80\"/><w:ind w:left=\"425\" w:hanging=\"425\"/>",
            &size(20)
        ),
    )
}

pub fn render(title: &str, out: &[Out], pics: &[Pic]) -> Result<Vec<u8>, String> {
    let mut b = Body::default();
    if !title.is_empty() {
        b.para("Title", &run(title), false);
    }
    for o in out {
        match o {
            Out::Heading(level, _, t) => {
                let t = b.line(t);
                b.para(&format!("Heading{level}"), &t, false);
            }
            Out::Para(lines) => {
                let lines: Vec<String> = lines.iter().map(|l| b.line(l)).collect();
                b.para("", &lines.join("<w:r><w:br/></w:r>"), false);
            }
            Out::List(items) => {
                for i in items {
                    let i = b.line(i);
                    b.para("ListBullet", &i, false);
                }
            }
            Out::Quote(paras) => {
                for p in paras {
                    let lines: Vec<String> = p.iter().map(|l| b.line(l)).collect();
                    b.para("QuoteText", &lines.join("<w:r><w:br/></w:r>"), false);
                }
            }
            Out::Code(_, code) => b.para("Code", &code_runs(code), false),
            Out::Figure(f) => b.figure(f, pics),
            Out::Refs(title, items) => {
                b.para("Heading1", &run(title), false);
                for (i, t) in items.iter().enumerate() {
                    let t = format!("{}{}", run(&format!("[{}] ", i + 1)), b.linked(t));
                    b.para("Bibliography", &t, false);
                }
            }
        }
    }
    let document = format!(
        "{HEAD}<w:document {W}><w:body>\n{}<w:sectPr><w:footerReference w:type=\"default\" r:id=\"footer\"/><w:pgSz w:w=\"11906\" w:h=\"16838\"/><w:pgMar w:top=\"1417\" w:right=\"1417\" w:bottom=\"1417\" w:left=\"1417\" w:header=\"708\" w:footer=\"708\" w:gutter=\"0\"/></w:sectPr></w:body></w:document>",
        b.xml
    );
    let mut rels = String::new();
    for (id, kind, to) in [
        ("styles", "styles", "styles.xml"),
        ("numbering", "numbering", "numbering.xml"),
        ("footer", "footer", "footer1.xml"),
    ] {
        rels.push_str(&format!(
            "<Relationship Id=\"{id}\" Type=\"{REL}/{kind}\" Target=\"{to}\"/>"
        ));
    }
    for (i, p) in pics.iter().enumerate() {
        rels.push_str(&format!(
            "<Relationship Id=\"pic{}\" Type=\"{REL}/image\" Target=\"media/{}\"/>",
            i + 1,
            p.file
        ));
    }
    for (i, u) in b.links.iter().enumerate() {
        rels.push_str(&format!(
            "<Relationship Id=\"link{}\" Type=\"{REL}/hyperlink\" Target=\"{}\" TargetMode=\"External\"/>",
            i + 1,
            esc(u)
        ));
    }
    let rels_of = |inner: &str| {
        format!(
            "{HEAD}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">{inner}</Relationships>"
        )
    };
    const PART: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml";
    let types = format!(
        "{HEAD}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Default Extension=\"png\" ContentType=\"image/png\"/><Default Extension=\"jpg\" ContentType=\"image/jpeg\"/><Override PartName=\"/word/document.xml\" ContentType=\"{PART}.document.main+xml\"/><Override PartName=\"/word/styles.xml\" ContentType=\"{PART}.styles+xml\"/><Override PartName=\"/word/numbering.xml\" ContentType=\"{PART}.numbering+xml\"/><Override PartName=\"/word/footer1.xml\" ContentType=\"{PART}.footer+xml\"/><Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/></Types>"
    );
    let root = rels_of(&format!(
        "<Relationship Id=\"doc\" Type=\"{REL}/officeDocument\" Target=\"word/document.xml\"/><Relationship Id=\"core\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/>"
    ));
    let core = format!(
        "{HEAD}<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:title>{}</dc:title></cp:coreProperties>",
        esc(title)
    );
    let numbering = format!(
        "{HEAD}<w:numbering {W}><w:abstractNum w:abstractNumId=\"0\"><w:multiLevelType w:val=\"hybridMultilevel\"/><w:lvl w:ilvl=\"0\"><w:start w:val=\"1\"/><w:numFmt w:val=\"bullet\"/><w:pStyle w:val=\"ListBullet\"/><w:lvlText w:val=\"•\"/><w:lvlJc w:val=\"left\"/></w:lvl></w:abstractNum><w:num w:numId=\"1\"><w:abstractNumId w:val=\"0\"/></w:num></w:numbering>"
    );
    let footer = format!(
        "{HEAD}<w:ftr {W}><w:p><w:pPr><w:jc w:val=\"center\"/></w:pPr><w:fldSimple w:instr=\" PAGE \"><w:r><w:t>1</w:t></w:r></w:fldSimple></w:p></w:ftr>"
    );
    let (styles, rels) = (styles(), rels_of(&rels));
    let texts = [
        ("[Content_Types].xml", types),
        ("_rels/.rels", root),
        ("docProps/core.xml", core),
        ("word/document.xml", document),
        ("word/_rels/document.xml.rels", rels),
        ("word/styles.xml", styles),
        ("word/numbering.xml", numbering),
        ("word/footer1.xml", footer),
    ];
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opt = zip::write::SimpleFileOptions::default();
    let fail = |e: String| format!("Word 문서를 만들지 못했습니다: {e}");
    let files = texts
        .iter()
        .map(|(n, t)| (n.to_string(), t.as_bytes()))
        .chain(
            pics.iter()
                .map(|p| (format!("word/media/{}", p.file), p.bytes.as_slice())),
        );
    for (name, bytes) in files {
        z.start_file(name, opt).map_err(|e| fail(e.to_string()))?;
        z.write_all(bytes).map_err(|e| fail(e.to_string()))?;
    }
    Ok(z.finish().map_err(|e| fail(e.to_string()))?.into_inner())
}

fn open(bytes: &[u8], name: &str) -> Result<String, String> {
    let fail = |e: String| format!("만든 Word 문서를 다시 읽지 못했습니다: {e}");
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| fail(e.to_string()))?;
    let mut xml = String::new();
    zip.by_name(name)
        .map_err(|e| fail(e.to_string()))?
        .read_to_string(&mut xml)
        .map_err(|e| fail(e.to_string()))?;
    Ok(xml)
}

/// 만든 파일을 다시 열어 보이는 글을 줄로 읽는다(확인용)
pub fn read_lines(bytes: &[u8]) -> Result<Vec<String>, String> {
    let xml = open(bytes, "word/document.xml")?;
    let body = xml.split_once("<w:body>").map_or("", |(_, b)| b);
    Ok(super::audit::text_lines(body, |tag| {
        tag == "/w:p" || tag == "w:br"
    }))
}

/// 걸린 주소들(확인용)
pub fn read_links(bytes: &[u8]) -> Result<Vec<String>, String> {
    let rels = open(bytes, "word/_rels/document.xml.rels")?;
    let links = rels.split("/hyperlink\" Target=\"").skip(1);
    Ok(links
        .filter_map(|l| l.split_once('"'))
        .map(|(u, _)| unescape(u))
        .collect())
}

/// 코드 상자마다 빈칸까지 그대로의 글(확인용)
pub fn read_code(bytes: &[u8]) -> Result<Vec<String>, String> {
    let xml = open(bytes, "word/document.xml")?;
    let boxes = xml.split("<w:pStyle w:val=\"Code\"/>").skip(1);
    Ok(boxes
        .filter_map(|b| b.split_once("</w:p>"))
        .map(|(b, _)| {
            let b = b.replace("<w:tab/>", "\t").replace("<w:br/>", "\n");
            let text = b.split('<').filter_map(|p| p.split_once('>'));
            unescape(&text.map(|(_, t)| t).collect::<String>())
        })
        .collect())
}
