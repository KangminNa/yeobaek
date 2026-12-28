//! 학회 형식(11-6): ACM, IEEE, KCC. 조판은 [`super::pdf`]가 하고, 여기서는 형식마다 다른 것만 정한다:
//! 용지와 단, 글자 크기, 앞부분(제목·저자·요약), 절 번호, 점검 목록.
//!
//! 치수의 근거
//! - ACM: `acmart` 클래스의 `sigconf`(Letter, 2단, 9pt)
//! - IEEE: `IEEEtran` 학회 형식(Letter, 2단, 10pt)
//! - KCC: 한국정보과학회 학술대회 LaTeX 양식과 그 안의 작성 요령(A4, 위 30·아래 20·양옆 10mm, 앞부분 1단·본문 2단)
//!
//! 저자 정보는 사용자가 적은 것만 쓴다. 이 컴퓨터에만 두고 모델에 보내지 않는다.

use serde::{Deserialize, Serialize};

use super::pdf::{self, Look};
use super::{Format, Inline, Out, one_line};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PaperInfo {
    /// 변환 화면에서 고친 제목. 비었으면 글의 제목. 변환에는 화면의 제목 칸이 그대로 가므로 여기서 읽지 않는다
    pub title: String,
    /// 심사용: 저자 정보를 지운다
    pub blind: bool,
    pub title_en: String,
    pub authors: Vec<Author>,
    /// 쉼표로 나눈 낱말
    pub keywords: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Author {
    pub name: String,
    pub name_en: String,
    pub org: String,
    pub org_en: String,
    pub email: String,
}

impl PaperInfo {
    /// 공백을 고르고 빈 저자를 뺀다
    pub fn tidy(&self) -> Self {
        let authors = self.authors.iter().map(|a| Author {
            name: one_line(&a.name),
            name_en: one_line(&a.name_en),
            org: one_line(&a.org),
            org_en: one_line(&a.org_en),
            email: one_line(&a.email),
        });
        Self {
            title: one_line(&self.title),
            blind: self.blind,
            title_en: one_line(&self.title_en),
            authors: authors.filter(|a| *a != Author::default()).collect(),
            keywords: self
                .keywords
                .split(',')
                .map(one_line)
                .filter(|k| !k.is_empty())
                .collect::<Vec<_>>()
                .join(", "),
        }
    }
}

/// 영문 칸이 비었으면 앞 칸을 쓴다
fn or<'a>(en: &'a str, ko: &'a str) -> &'a str {
    if en.is_empty() { ko } else { en }
}

const ABSTRACT: &[&str] = &[
    "요약",
    "초록",
    "국문요약",
    "국문초록",
    "논문요약",
    "논문초록",
    "abstract",
];
/// 번호를 붙이지 않는 절
const UNNUMBERED: &[&str] = &[
    "감사의글",
    "감사의말",
    "사사",
    "acknowledgment",
    "acknowledgments",
    "acknowledgement",
    "acknowledgements",
];

fn plain(l: &[Inline]) -> String {
    l.iter()
        .map(|i| match i {
            Inline::Text(t) | Inline::Url(t) | Inline::Link(t, _) | Inline::Code(t) => t.clone(),
            Inline::Bold(_) => String::new(),
            Inline::Cite(n) => super::html::cite_text(n),
        })
        .collect()
}

fn is_one_of(l: &[Inline], words: &[&str]) -> bool {
    let t: String = plain(l).split_whitespace().collect();
    words.contains(&t.to_lowercase().as_str())
}

/// 본문 맨 앞의 "# 요약" 절
pub struct Abstract {
    /// 사용자가 적은 절 제목. 형식의 이름("요 약", "Abstract")으로 바뀐다
    pub heading: String,
    paras: Vec<Out>,
}

pub fn take_abstract(out: &mut Vec<Out>) -> Option<Abstract> {
    let Some(Out::Heading(_, _, t)) = out.first() else {
        return None;
    };
    if !is_one_of(t, ABSTRACT) {
        return None;
    }
    let heading = plain(t);
    let n = out[1..]
        .iter()
        .take_while(|o| matches!(o, Out::Para(_)))
        .count();
    if n == 0 {
        return None;
    }
    let paras = out.drain(..=n).skip(1).collect();
    Some(Abstract { heading, paras })
}

fn roman(mut n: usize) -> String {
    let mut s = String::new();
    for (v, r) in [
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ] {
        while n >= v {
            s.push_str(r);
            n -= v;
        }
    }
    s
}

/// 절 번호를 붙인다. 사용자가 번호를 적은 글이면 하나도 붙이지 않는다. 붙인 수를 돌려준다
pub fn number_headings(out: &mut [Out], format: Format) -> usize {
    // `1.`, `2.3`이나 첫 절의 `1 `. "3 가지 이유"처럼 숫자로 시작하는 제목은 번호가 아니다
    let by_hand = |t: &str| {
        let n = t.split_whitespace().next().unwrap_or_default();
        n.starts_with(|c: char| c.is_ascii_digit())
            && n.chars().all(|c| c.is_ascii_digit() || c == '.')
            && (n == "1" || n.contains('.'))
            && n.len() < t.trim().len()
    };
    let mut top = 3;
    let mut done = false;
    for o in out.iter() {
        if let Out::Heading(level, _, t) = o {
            top = top.min(*level);
            done |= by_hand(&plain(t));
        }
    }
    let (mut count, mut made) = ([0usize; 3], 0);
    for o in out {
        let Out::Heading(level, number, t) = o else {
            continue;
        };
        *level -= top - 1;
        if done || is_one_of(t, UNNUMBERED) {
            continue;
        }
        let i = *level - 1;
        count[i] += 1;
        count[i + 1..].fill(0);
        // 큰 절 없이 작은 절부터 나와도 0이 되지 않게
        count[..i].iter_mut().for_each(|c| *c = (*c).max(1));
        let [a, b, c] = count;
        *number = match (format, i) {
            (Format::Ieee, 0) => format!("{}.", roman(a)),
            (Format::Ieee, 1) => format!("{}.", letter(b)),
            (Format::Ieee, _) => format!("{c})"),
            (Format::Kcc, 0) => format!("{a}."),
            (_, 0) => a.to_string(),
            (_, 1) => format!("{a}.{b}"),
            _ => format!("{a}.{b}.{c}"),
        };
        made += 1;
    }
    made
}

fn letter(n: usize) -> char {
    char::from(b'A' + ((n - 1) % 26) as u8)
}

/// 캡션의 앞머리: 그림이나 표의 이름과 번호
pub fn caption(format: Format, table: bool, n: usize, text: &str) -> (String, String) {
    let (label, gap) = match (format, table) {
        (Format::Ieee, true) => (format!("TABLE {}", roman(n)), "\n"),
        (Format::Ieee, false) => (format!("Fig. {n}"), ". "),
        (Format::Acm, true) => (format!("Table {n}"), ": "),
        (Format::Acm, false) => (format!("Figure {n}"), ": "),
        (_, true) => (format!("표 {n}"), ". "),
        (_, false) => (format!("그림 {n}"), ". "),
    };
    let all = if text.is_empty() {
        label.clone()
    } else {
        format!("{label}{gap}{text}")
    };
    (label, all)
}

const SERIF_EN: &str = "(\"TeX Gyre Termes\", \"NanumMyeongjo\")";

const IEEE: &str =
    "#set page(width: 8.5in, height: 11in, columns: 2, margin: (x: 50pt, top: 55pt, bottom: 64pt))
#set columns(gutter: 12pt)
#set text(font: (\"TeX Gyre Termes\", \"NanumMyeongjo\"), size: 10pt, lang: \"en\", hyphenate: true)
#set par(justify: true, first-line-indent: (amount: 1em, all: true), leading: 0.5em, spacing: 0.5em)
#set list(marker: [•], indent: 10pt, body-indent: 9pt)
#show list: set block(above: 0.8em, below: 0.8em)
#show heading: set text(size: 10pt, weight: \"regular\", hyphenate: false)
#show heading: set par(first-line-indent: 0pt, justify: false)
#show heading: set block(above: 1.2em, below: 0.7em)
#show heading.where(level: 1): it => align(center, smallcaps(it))
#show heading.where(level: 2): set text(style: \"italic\")
#show heading.where(level: 3): set text(style: \"italic\")
";

const ACM: &str = "#set page(width: 8.5in, height: 11in, columns: 2, margin: (x: 53.8pt, top: 83.7pt, bottom: 84.6pt))
#set columns(gutter: 23.9pt)
#set text(font: (\"Linux Libertine O\", \"NanumMyeongjo\"), size: 9pt, lang: \"en\", hyphenate: true)
#set par(justify: true, first-line-indent: 10pt, leading: 0.55em, spacing: 0.55em)
#set list(marker: [•], indent: 8pt)
#show list: set block(above: 0.9em, below: 0.9em)
#show heading: set text(size: 10.9pt, weight: \"bold\", hyphenate: false)
#show heading: set par(first-line-indent: 0pt, justify: false)
#show heading: set block(above: 1.2em, below: 0.6em)
#show heading.where(level: 3): set text(size: 9pt, weight: \"regular\", style: \"italic\")
";

const KCC: &str = "#set page(paper: \"a4\", columns: 2, margin: (x: 10mm, top: 30mm, bottom: 20mm))
#set columns(gutter: 10pt)
#set text(font: (\"TeX Gyre Termes\", \"NanumMyeongjo\"), size: 10pt, lang: \"ko\", hyphenate: false)
#set par(justify: true, first-line-indent: (amount: 1em, all: true), leading: 0.8em, spacing: 0.8em)
#set list(marker: [•], indent: 1em)
#show heading: set text(size: 10pt, weight: \"bold\")
#show heading: set par(first-line-indent: 0pt, justify: false)
#show heading: set block(above: 1.5em, below: 1em)
#show heading.where(level: 1): set text(size: 12pt)
";

pub struct Front {
    pub look: Look,
    /// 앞부분에 앱이 더한 줄(차례대로. 제목부터)
    pub added: Vec<String>,
}

/// 소속이 같은 저자끼리 한 줄로: 이름들, 소속, 이름들, 소속…
fn by_org<'a>(who: impl Iterator<Item = (&'a String, &'a String)>) -> Vec<String> {
    let mut groups: Vec<(&str, Vec<&str>)> = Vec::new();
    for (name, org) in who {
        match groups.iter_mut().find(|g| g.0 == org) {
            Some(g) => g.1.push(name),
            None => groups.push((org, vec![name])),
        }
    }
    groups
        .into_iter()
        .flat_map(|(org, mut names)| {
            names.retain(|n| !n.is_empty());
            [names.join(", "), org.to_string()]
        })
        .filter(|l| !l.is_empty())
        .collect()
}

/// 앞부분을 만든다. 저자와 소속은 적은 그대로
pub fn front(format: Format, title: &str, info: &PaperInfo, abs: Option<&Abstract>) -> Front {
    let mut added: Vec<String> = Vec::new();
    let mut say = |s: &str| {
        added.push(s.to_string());
        pdf::text(s)
    };
    let authors: &[Author] = if info.blind { &[] } else { &info.authors };
    let paras =
        |look: &Look| -> String { abs.map_or(String::new(), |a| pdf::body(&a.paras, &[], look)) };
    let mut look = Look {
        numbered: false,
        centered: true,
        ..Look::default()
    };
    match format {
        Format::Kcc => {
            look.set = KCC.into();
            look.width = 93.0;
            (look.caption, look.source, look.refs) = ("10pt", "9.5pt", "10pt");
            look.code = 8.0;
            let mut top = format!("#text(size: 16pt, weight: \"bold\")[{}]\n\n", say(title));
            // 심사용은 저자 자리를 비워 둔다(양식과 같게)
            let who = |lines: Vec<String>, gap: &str, say: &mut dyn FnMut(&str) -> String| {
                if info.blind {
                    return format!("#v({gap})\n");
                }
                let lines: Vec<String> = lines.iter().map(|l| say(l)).collect();
                format!(
                    "#text(weight: \"bold\")[{}]\n\n",
                    lines.join("#linebreak();")
                )
            };
            let mut ko = by_org(authors.iter().map(|a| (&a.name, &a.org)));
            let mails: Vec<&str> = authors
                .iter()
                .map(|a| a.email.as_str())
                .filter(|e| !e.is_empty())
                .collect();
            if !mails.is_empty() {
                ko.push(mails.join(", "));
            }
            top.push_str(&who(ko, "40pt", &mut say));
            let en = by_org(authors.iter().map(|a| (&a.name_en, &a.org_en)));
            let title_en = if info.title_en.is_empty() {
                String::new()
            } else {
                format!(
                    "#text(size: 14pt, weight: \"bold\")[{}]\n\n",
                    say(&info.title_en)
                )
            };
            top.push_str(&title_en);
            top.push_str(&who(en, "26pt", &mut say));
            if abs.is_some() {
                top.push_str(&format!(
                    "#v(2mm)\n#text(weight: \"bold\")[{}]\n\n#box(width: 158mm)[#set align(left)\n#set text(size: 9pt)\n#set par(justify: true, leading: 0.6em)\n{}]\n",
                    say("요 약"),
                    paras(&look)
                ));
            }
            look.front = place(&top, "6mm");
        }
        Format::Ieee | Format::Acm => {
            let acm = format == Format::Acm;
            if acm {
                look.set = ACM.into();
                look.width = 84.0;
                (look.caption, look.source, look.refs) = ("9pt", "8pt", "7pt");
                look.bold_caption = true;
            } else {
                look.set = IEEE.into();
                look.width = 88.0;
                (look.caption, look.source, look.refs) = ("8pt", "7.5pt", "8pt");
                look.split_cites = true;
                look.left_figure_caption = true;
            }
            let (font, size, weight) = if acm {
                (
                    "(\"Linux Biolinum O\", \"NanumMyeongjo\")",
                    "17.2pt",
                    "bold",
                )
            } else {
                (SERIF_EN, "24pt", "regular")
            };
            look.code = 7.5;
            let mut top = format!(
                "#text(font: {font}, size: {size}, weight: \"{weight}\")[{}]\n\n#v(3mm)\n",
                say(or(&info.title_en, title))
            );
            for row in authors.chunks(3) {
                let cells: Vec<String> = row
                    .iter()
                    .map(|a| {
                        let (name, org) = (or(&a.name_en, &a.name), or(&a.org_en, &a.org));
                        let mut c: Vec<String> = Vec::new();
                        if !name.is_empty() {
                            let size = if acm { "12pt" } else { "11pt" };
                            c.push(format!("#text(size: {size})[{}];", say(name)));
                        }
                        if !org.is_empty() {
                            let t = say(org);
                            c.push(if acm { t } else { format!("#emph[{t}];") });
                        }
                        if !a.email.is_empty() {
                            c.push(say(&a.email));
                        }
                        format!("[{}]", c.join("#linebreak();"))
                    })
                    .collect();
                top.push_str(&format!(
                    "#text(size: 10pt)[#grid(columns: (1fr,) * {}, gutter: 12pt, {})]\n\n#v(2mm)\n",
                    row.len(),
                    cells.join(", ")
                ));
            }
            look.front = place(&top, if acm { "8mm" } else { "10mm" });
            let words = (!info.keywords.is_empty()).then_some(info.keywords.as_str());
            if acm {
                for (name, inner) in [
                    ("Abstract", abs.map(|_| None)),
                    ("Keywords", words.map(Some)),
                ] {
                    let Some(inner) = inner else { continue };
                    let head = say(name);
                    let inner = inner.map_or_else(|| paras(&look), &mut say);
                    look.front
                        .push_str(&format!("#heading(level: 1)[{head}]\n\n{inner}\n\n"));
                }
            } else {
                let part = |name: String, inner: String| {
                    format!(
                        "#[#set text(size: 9pt, weight: \"bold\")\n#set par(leading: 0.45em)\n#text(style: \"italic\")[{}];{inner}]\n\n",
                        name
                    )
                };
                if abs.is_some() {
                    // 앞머리와 같은 줄에서 이어진다
                    let inner = paras(&look);
                    let inner = inner.replacen("#par[", "#[", 1);
                    look.front.push_str(&part(say("Abstract—"), inner));
                }
                if let Some(w) = words {
                    let (head, inner) = (say("Index Terms—"), say(w));
                    look.front.push_str(&part(head, inner));
                }
            }
        }
        _ => unreachable!("학회 형식만"),
    }
    Front { look, added }
}

/// 두 단에 걸쳐 쪽 맨 위에
fn place(inner: &str, gap: &str) -> String {
    format!(
        "#place(top + center, float: true, scope: \"parent\", clearance: {gap})[#set align(center)\n#set par(first-line-indent: 0pt, justify: false, spacing: 0.9em)\n{inner}]\n\n"
    )
}

/// 채워야 할 빈칸과 내보내기 전 확인
pub fn check(
    format: Format,
    info: &PaperInfo,
    text: &str,
    has_abstract: bool,
    refs: usize,
    blanks: &mut Vec<String>,
    before: &mut Vec<String>,
) {
    let kcc = format == Format::Kcc;
    if !has_abstract {
        blanks.push("요약이 없습니다. 본문 맨 앞에 \"# 요약\"을 쓰고 그 아래에 적으세요".into());
    }
    if info.authors.is_empty() {
        blanks.push("저자가 비었습니다".into());
    }
    for (i, a) in info.authors.iter().enumerate() {
        let mut none: Vec<&str> = Vec::new();
        let mut need = |v: &str, what| {
            if v.is_empty() {
                none.push(what);
            }
        };
        if kcc {
            need(&a.name, "이름");
            need(&a.org, "소속");
            need(&a.name_en, "영문 이름");
            need(&a.org_en, "영문 소속");
        } else {
            need(or(&a.name_en, &a.name), "이름");
            need(or(&a.org_en, &a.org), "소속");
        }
        need(&a.email, "이메일");
        if !none.is_empty() {
            blanks.push(format!("저자 {}: {}", i + 1, none.join(", ")));
        }
    }
    if kcc && info.title_en.is_empty() {
        blanks.push("영문 제목이 비었습니다".into());
    }
    if !kcc && info.keywords.is_empty() {
        blanks.push("키워드가 비었습니다".into());
    }
    if refs == 0 {
        blanks.push("참고문헌이 없습니다".into());
    } else {
        before.push(format!(
            "참고문헌 {refs}개를 적은 그대로 냈습니다. 저자, 학술지, 연도가 다 있는지 보세요"
        ));
    }
    if info.blind {
        let low = text.to_lowercase();
        let found = info
            .authors
            .iter()
            .flat_map(|a| [&a.name, &a.name_en, &a.email, &a.org, &a.org_en])
            // 발표자 표시는 이름이 아니다
            .map(|w| w.trim_end_matches(['°', '○', '*']).trim())
            .filter(|w| w.chars().count() > 1 && low.contains(&w.to_lowercase()));
        for w in found.collect::<std::collections::BTreeSet<_>>() {
            before.push(format!("심사용인데 본문에 저자 정보가 있습니다: {w}"));
        }
        before.push("감사의 글, 과제 번호, 자기 인용에 저자가 드러나는지 보세요".into());
    } else {
        before.push(
            "저자 정보가 들어갑니다. 심사용에서 지워야 하는 학회면 \"심사용\"을 켜세요".into(),
        );
    }
    if kcc && !info.blind && !info.authors.iter().any(|a| a.name.contains(['°', '○'])) {
        before.push("발표자 이름 뒤에 °를 붙이세요(예: 홍길동°)".into());
    }
    before.push(match format {
        Format::Kcc => {
            "학술대회 LaTeX 양식의 작성 요령에 맞췄습니다. 올해 모집 공고의 양식과 다르지 않은지 보세요".into()
        }
        Format::Acm => "심사용 PDF입니다. CCS 분류, 인용 형식, 저작권 문구는 넣지 않습니다. 게재 확정본은 ACM이 acmart(LaTeX)나 Word 원본을 받습니다".into(),
        _ => "IEEE 학회 형식의 치수에 맞췄습니다. 제출처가 PDF eXpress 검사를 요구하면 거기서 확인하세요".into(),
    });
}

/// 쪽 수가 정해진 형식이면 알린다
pub fn pages(format: Format, n: usize) -> Option<String> {
    (format == Format::Kcc && !(2..=4).contains(&n))
        .then(|| format!("KCC는 2쪽 이상 4쪽 이내입니다(지금 {n}쪽)"))
}
