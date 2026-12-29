//! 조각을 HTML로. 블로그(HTML)와 미리보기가 쓴다.

use yeobaek_core::doc::{self, Span};
use yeobaek_core::text::one_line;

use super::{Inline, Out};

pub(super) const STYLE: &str = "body{max-width:680px;margin:40px auto;padding:0 20px;font-family:system-ui,sans-serif;font-size:17px;line-height:1.8;color:#111}\
figure{margin:1.6em 0}img{max-width:100%;height:auto}table{border-collapse:collapse}th,td{padding:4px 12px;border-bottom:1px solid #ddd;text-align:left}\
figcaption,.source{color:#555;font-size:.85em}blockquote{margin:0;padding-left:14px;border-left:3px solid #111}body>blockquote{margin:1.6em 0}li,p,td{overflow-wrap:anywhere}\
pre{margin:1.6em 0;padding:12px 14px;border:1px solid #ddd;overflow-x:auto;font-size:.88em;line-height:1.5;tab-size:4}";

pub(crate) fn esc(s: &str) -> String {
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
pub(super) fn linked(s: &str) -> String {
    doc::spans(s)
        .into_iter()
        .map(|x| match x {
            Span::Url(u) => link(&u, &u),
            Span::Link(t, u) => link(&t, &u),
            Span::Text(t) => esc(&t),
            Span::Cite(raw, _) => esc(&raw),
            Span::Code(t) => code(&t),
            Span::Bold(on) => strong(on).into(),
        })
        .collect()
}

fn link(t: &str, u: &str) -> String {
    format!("<a href=\"{}\">{}</a>", esc(u), esc(t))
}

fn code(t: &str) -> String {
    format!("<code>{}</code>", esc(t))
}

pub(super) fn strong(on: bool) -> &'static str {
    if on { "<strong>" } else { "</strong>" }
}

pub(super) fn cite_text(ns: &[usize]) -> String {
    let ns: Vec<String> = ns.iter().map(usize::to_string).collect();
    format!("[{}]", ns.join(", "))
}

pub(super) fn html_line(line: &[Inline]) -> String {
    line.iter()
        .map(|i| match i {
            Inline::Text(t) => esc(t),
            Inline::Url(u) => link(u, u),
            Inline::Link(t, u) => link(t, u),
            Inline::Cite(n) => cite_text(n),
            Inline::Code(t) => code(t),
            Inline::Bold(on) => strong(*on).into(),
        })
        .collect()
}

pub(super) fn html(out: &[Out], src: impl Fn(usize) -> String) -> String {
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
            Out::Quote(paras) => {
                h.push_str("<blockquote>\n");
                for p in paras {
                    let lines: Vec<String> = p.iter().map(|l| html_line(l)).collect();
                    h.push_str(&format!("<p>{}</p>\n", lines.join("<br>\n")));
                }
                h.push_str("</blockquote>\n");
            }
            Out::Code(lang, code) => {
                let class = if lang.is_empty() {
                    String::new()
                } else {
                    format!(" class=\"language-{}\"", esc(lang))
                };
                h.push_str(&format!("<pre><code{class}>{}\n</code></pre>\n", esc(code)));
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
                            .map(|c| format!("<{tag}>{}</{tag}>", esc(&one_line(c))))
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

/// [`page`]가 만든 문서에서 제목 뒤의 본문만
pub(crate) fn body_of(page: &str) -> &str {
    let body = page.split_once("<body>\n").map_or(page, |(_, b)| b);
    let body = match body.strip_prefix("<h1>") {
        Some(b) => b.split_once("</h1>\n").map_or(b, |(_, b)| b),
        None => body,
    };
    body.strip_suffix("</body>\n</html>\n").unwrap_or(body)
}

pub(super) fn page(title: &str, body: &str) -> String {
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
