//! 조각을 마크다운으로, 그리고 미리보기로 쓸 HTML로.

use yeobaek_core::doc::{self, Span};
use yeobaek_core::text::one_line;

use super::html::{cite_text, strong};
use super::{Inline, Out};

/// 글자 그대로 보이게 표시 글자를 막는다. `first`면 줄 머리에서만 뜻이 있는 것도
pub(super) fn md(s: &str, first: bool) -> String {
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

/// `[글](주소)`. 주소에 괄호나 표시 글자가 있으면 `<…>`로 감싼다
fn md_link(t: &str, u: &str) -> String {
    let t = md(t, false);
    if !u.contains(['(', ')', '\\', '&', '*', '_']) {
        return format!("[{t}]({u})");
    }
    // `&copy;`처럼 읽히는 것만 막는다
    let mut to = String::new();
    for (i, part) in u.replace('\\', "\\\\").split('&').enumerate() {
        let entity = part.split_once(';').is_some_and(|(n, _)| {
            !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '#')
        });
        if i > 0 {
            to.push_str(if entity { "\\&" } else { "&" });
        }
        to.push_str(part);
    }
    format!("[{t}](<{to}>)")
}

/// 코드 안의 울타리보다 길게 감싼다
fn md_code(lang: &str, code: &str) -> String {
    let run = |l: &str| l.trim_start().bytes().take_while(|b| *b == b'`').count();
    let fence = "`".repeat(code.lines().map(run).max().unwrap_or(0).max(2) + 1);
    format!("{fence}{lang}\n{code}\n{fence}")
}

/// 줄의 조각: 다 만든 글이나 `**`
enum Piece {
    Text(String),
    Bold(bool),
}

/// 조각을 잇는다. 마크다운은 `**글(말)**은`처럼 문장 부호와 글자 사이에 닫는 `**`를 굵게로 읽지 않는다.
/// 그런 곳만 `<strong>`으로 적는다
fn join(pieces: &[Piece]) -> String {
    let mut out = String::new();
    let mut stars = false;
    for (i, p) in pieces.iter().enumerate() {
        match p {
            Piece::Text(t) => out.push_str(t),
            Piece::Bold(on) => {
                if *on {
                    stars = reads_as_bold(out.chars().next_back(), &pieces[i + 1..]);
                }
                out.push_str(if stars { "**" } else { strong(*on) });
            }
        }
    }
    out
}

/// `**`로 적어도 굵게로 읽히는가. `inside`는 여는 `**` 바로 뒤부터
fn reads_as_bold(before: Option<char>, inside: &[Piece]) -> bool {
    let end = inside.iter().position(|p| matches!(p, Piece::Bold(false)));
    let (inside, rest) = inside.split_at(end.unwrap_or(inside.len()));
    let text = join(inside);
    let after = match rest.get(1) {
        Some(Piece::Text(t)) => t.chars().next(),
        Some(Piece::Bold(_)) => Some('*'),
        None => None,
    };
    let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    let apart = |c: Option<char>| {
        c.is_none_or(|c| c.is_whitespace() || (c.is_ascii_punctuation() && c != '*'))
    };
    (word(text.chars().next()) || apart(before)) && (word(text.chars().next_back()) || apart(after))
}

pub(super) fn md_line(line: &[Inline]) -> String {
    let piece = |(i, x): (usize, &Inline)| match x {
        Inline::Text(t) => Piece::Text(md(t, i == 0)),
        Inline::Url(u) => Piece::Text(format!("<{u}>")),
        Inline::Link(t, u) => Piece::Text(md_link(t, u)),
        Inline::Cite(n) => Piece::Text(md(&cite_text(n), false)),
        Inline::Code(t) => Piece::Text(format!("`{t}`")),
        Inline::Bold(on) => Piece::Bold(*on),
    };
    join(&line.iter().enumerate().map(piece).collect::<Vec<_>>())
}

pub(super) fn md_linked(s: &str, first: bool) -> String {
    let piece = |(i, x): (usize, Span)| match x {
        Span::Url(u) => Piece::Text(format!("<{u}>")),
        Span::Link(t, u) => Piece::Text(md_link(&t, &u)),
        Span::Text(t) => Piece::Text(md(&t, first && i == 0)),
        Span::Cite(raw, _) => Piece::Text(md(&raw, false)),
        Span::Code(t) => Piece::Text(format!("`{t}`")),
        Span::Bold(on) => Piece::Bold(on),
    };
    let pieces = doc::spans(s).into_iter().enumerate().map(piece);
    join(&pieces.collect::<Vec<_>>())
}

/// 제목 끝의 #은 표시로 읽혀 사라진다
pub(super) fn md_ending(t: String) -> String {
    let mut kept = t.trim_end_matches('#').len();
    // 글이 #뿐이면 첫 #은 줄 머리라 이미 막혀 있다
    if (kept - t[..kept].trim_end_matches('\\').len()) % 2 == 1 {
        kept = t.len().min(kept + 1);
    }
    format!("{}{}", &t[..kept], "\\#".repeat(t.len() - kept))
}

pub(super) fn markdown(title: &str, out: &[Out], src: impl Fn(usize) -> String) -> String {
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
            Out::Quote(paras) => {
                let para = |p: &Vec<Vec<Inline>>| {
                    let lines: Vec<String> =
                        p.iter().map(|l| format!("> {}", md_line(l))).collect();
                    lines.join("  \n")
                };
                m.push(paras.iter().map(para).collect::<Vec<_>>().join("\n>\n"));
            }
            Out::Code(lang, code) => m.push(md_code(lang, code)),
            Out::Figure(f) => {
                if let Some(p) = f.picture {
                    m.push(format!("![{}]({})", md(&f.alt, false), src(p)));
                }
                if let Some((cols, rows)) = &f.table {
                    let row = |r: &[String]| {
                        let cells: Vec<String> =
                            r.iter().map(|c| md(&one_line(c), false)).collect();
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
pub(super) fn md_to_html(source: &str) -> String {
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
