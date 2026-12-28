//! 바꾼 글이 원문과 같은 문장인지 견준다. 0이 아니면 복사와 저장을 잠근다.
//! 줄이 남는 형식은 줄끼리([`audit`]), PDF는 글자 흐름으로([`audit_stream`]) 견준다.

use std::collections::{BTreeSet, HashMap, HashSet};

use unicode_normalization::UnicodeNormalization;
use yeobaek_core::doc::{self, Part, Span};
use yeobaek_core::text::{one_line, sentences};

use super::read::cited_spans;
use super::{Audit, Out, short};

/// 원문의 줄. 코드의 줄에서는 `[1]`도 `[글](주소)`도 글자 그대로다
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Line {
    pub text: String,
    pub code: bool,
}

impl Line {
    fn pattern(&self, top: usize, chars: fn(&str) -> Vec<char>) -> Pattern {
        if self.code {
            vec![Some(chars(&self.text))]
        } else {
            pattern(&self.text, top, chars)
        }
    }
}

/// 줄끼리 견주어서는 보이지 않는 것: 걸린 주소와, 코드의 빈칸
pub(super) struct Marks {
    links: Vec<String>,
    code: Vec<String>,
}

impl Marks {
    pub(super) fn of(text: &str) -> Self {
        let rows: Vec<&str> = text.lines().collect();
        let fences = doc::code_fences(text);
        let code = fences.iter().map(|(a, b)| rows[a + 1..*b].join("\n"));
        let outside = |i: &usize| !fences.iter().any(|(a, b)| (a..=b).contains(&i));
        let links = (0..rows.len())
            .filter(outside)
            .flat_map(|i| doc::spans(rows[i]))
            .filter_map(|s| match s {
                Span::Link(_, u) => Some(u),
                _ => None,
            });
        Self {
            links: links.collect(),
            code: code.collect(),
        }
    }

    pub(super) fn check_html(&self, html: &str, a: &mut Audit) {
        let cut = |from: &str, to: &str| -> Vec<String> {
            let each = html.split(from).skip(1);
            let each = each.filter_map(|p| p.split_once(to));
            each.map(|(p, _)| p.to_string()).collect()
        };
        let links = cut("<a href=\"", "\"");
        let links: Vec<String> = links.iter().map(|l| unescape(l)).collect();
        self.check_links(&links, a);
        let code = cut("<pre><code", "</code></pre>");
        let code: Vec<String> = code
            .iter()
            .filter_map(|c| c.split_once('>'))
            .map(|(_, c)| unescape(c.strip_suffix('\n').unwrap_or(c)))
            .collect();
        self.check_code(&code, a);
    }

    pub(super) fn check_links(&self, found: &[String], a: &mut Audit) {
        let found: HashSet<Vec<u8>> = found.iter().map(|u| unpercent(u)).collect();
        for u in self.links.iter().filter(|u| !found.contains(&unpercent(u))) {
            a.changed += 1;
            a.examples
                .push(format!("링크의 주소가 빠졌습니다: {}", short(u)));
        }
    }

    pub(super) fn check_code(&self, found: &[String], a: &mut Audit) {
        // Word는 제어 글자를 담지 못한다
        let kept = |s: &String| -> String {
            let space = |c: char| {
                if c.is_control() && c.is_whitespace() && !"\t\n".contains(c) {
                    ' '
                } else {
                    c
                }
            };
            s.chars().map(space).filter(|c| !is_hidden(*c)).collect()
        };
        if !self.code.iter().map(kept).eq(found.iter().map(kept)) {
            a.changed += 1;
            a.examples.push("코드의 빈칸이나 줄이 달라졌습니다".into());
        }
    }
}

/// `%ED%95`와 `한`은 같은 주소다
fn unpercent(u: &str) -> Vec<u8> {
    let b = u.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = b
            .get(i + 1..i + 3)
            .filter(|h| b[i] == b'%' && h.iter().all(u8::is_ascii_hexdigit));
        let code = hex.and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        out.push(code.unwrap_or(b[i]));
        i += if code.is_some() { 3 } else { 1 };
    }
    out
}

pub(super) fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&amp;", "&")
}

/// 글로만 붙여 넣을 때의 것. 코드는 줄과 빈칸을 지킨다
pub(super) fn plain_text(html: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for (i, part) in html.split("<pre>").enumerate() {
        let (code, rest) = part
            .split_once("</pre>")
            .filter(|_| i > 0)
            .unwrap_or(("", part));
        if let Some((_, c)) = code.split_once('>') {
            out.push(unescape(
                c.trim_end_matches("</code>").trim_end_matches('\n'),
            ));
        }
        out.extend(visible_lines(rest));
    }
    out.join("\n\n")
}

/// HTML을 보이는 글의 줄로. 만든 코드와 따로, 태그를 떼고 글자를 푼다
pub(super) fn visible_lines(html: &str) -> Vec<String> {
    const INLINE: &[&str] = &["a", "em", "strong", "code", "del"];
    let body = html
        .split_once("<body>")
        .map_or(html, |(_, b)| b.trim_end());
    text_lines(body, |tag| !INLINE.contains(&tag.trim_start_matches('/')))
}

/// 태그를 떼고 글자를 풀어 줄로. `breaks`는 줄을 가르는 태그인가(닫는 태그는 `/`로 시작)
pub(super) fn text_lines(body: &str, breaks: impl Fn(&str) -> bool) -> Vec<String> {
    let mut text = String::new();
    let mut rest = body;
    let mut code = false;
    // 줄바꿈은 코드 안에서만 뜻이 있다
    let seen = |t: &str, code: bool| {
        if code {
            t.to_string()
        } else {
            t.replace('\n', " ")
        }
    };
    while let Some(open) = rest.find('<') {
        text.push_str(&seen(&rest[..open], code));
        let Some(close) = rest[open..].find('>') else {
            break;
        };
        let name = rest[open + 1..open + close]
            .trim_end_matches('/')
            .split(' ')
            .next()
            .unwrap_or("");
        match name {
            "pre" => code = true,
            "/pre" => code = false,
            "w:tab" => text.push(' '),
            _ => {}
        }
        if breaks(name) {
            text.push('\n');
        }
        rest = &rest[open + close + 1..];
    }
    text.push_str(&seen(rest, code));
    text.lines()
        .map(|l| one_line(&unescape(l)))
        .filter(|l| !l.is_empty())
        .collect()
}

/// 보이지 않는 글자(제어 글자, 폭 없는 글자)는 견주지 않는다. 형식에 따라 넣을 수 없는 것이 있다
pub(super) fn is_hidden(c: char) -> bool {
    (c.is_control() && !c.is_whitespace())
        || matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}'
            | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{fffe}' | '\u{ffff}')
}

/// 원문에서 결과에 그대로 있어야 할 줄. 구조로 읽은 것([`doc::parse`])과 따로 원문 줄에서 바로 뽑는다:
/// 자리 줄과, 출처로 나간 줄만 뺀다
pub(super) fn own_lines(text: &str, parts: &[Part]) -> Vec<Line> {
    // `[01]`과 `[1]`은 같은 번호다
    let plain = |l: &str| match doc::numbered(l) {
        Some((n, t)) => format!("[{n}] {}", one_line(&t)),
        None => one_line(l),
    };
    let mut listed: Vec<String> = Vec::new();
    for p in parts {
        if let Part::Refs { title, items } = p {
            listed.extend(title.iter().map(|t| one_line(t)));
            listed.extend(items.iter().map(|(n, t)| format!("[{n}] {}", one_line(t))));
        }
    }
    let mut listed = listed.into_iter().peekable();
    let mut fences = doc::code_fences(text).into_iter().peekable();
    let rows: Vec<&str> = text.lines().collect();
    text.lines()
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty())
        .filter_map(|(i, l)| {
            while fences.next_if(|(_, close)| *close < i).is_some() {}
            if let Some((open, close)) = fences.peek().filter(|(open, _)| *open <= i) {
                let inside = i != *open && i != *close;
                return inside.then(|| Line {
                    text: one_line(l),
                    code: true,
                });
            }
            if doc::marker_id(l.trim_end()).is_some() {
                return None;
            }
            if let Some(q) = doc::quoted(&rows, i) {
                return (!q.is_empty()).then(|| Line {
                    text: one_line(q),
                    code: false,
                });
            }
            let bare = doc::heading(l.trim_end())
                .map(|(_, t)| t)
                .or_else(|| doc::list_item(l.trim_end()))
                .unwrap_or(l);
            if listed.next_if(|x| *x == plain(bare)).is_some() {
                return None;
            }
            Some(Line {
                text: one_line(bare),
                code: false,
            })
        })
        .collect()
}

/// 앱이 더했다고 밝히는 줄(차례대로)
/// `numbered`면 출처 앞에 번호를 글로 적고, `bullets`면 목록의 점이 글자로 나온다
pub(super) fn added_lines(title: &str, out: &[Out], numbered: bool, bullets: bool) -> Vec<String> {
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
                v.extend(f.source.as_deref().map(doc::shown));
            }
            Out::Refs(t, items) => {
                v.push(t.clone());
                v.extend(
                    items
                        .iter()
                        .map(|t| doc::shown(t))
                        .enumerate()
                        .map(|(i, t)| {
                            if numbered {
                                format!("[{}] {t}", i + 1)
                            } else {
                                t
                            }
                        }),
                );
            }
            Out::List(items) if bullets => v.extend(items.iter().map(|_| "•".to_string())),
            _ => {}
        }
    }
    v.iter()
        .map(|s| one_line(s))
        .filter(|s| !seen(s).is_empty())
        .collect()
}

/// 본문의 문장 수. 코드는 세지 않는다
fn words(own: &[Line]) -> usize {
    let text = own.iter().filter(|l| !l.code);
    text.map(|l| count(&l.text)).sum()
}

pub(super) fn count(line: &str) -> usize {
    sentences(line).len().max(1)
}

/// 보이지 않는 글자를 빼고 빈칸을 하나로 한 줄
pub(super) fn seen(line: &str) -> String {
    one_line(&line.replace(is_hidden, ""))
}

/// 빈 곳과 보이지 않는 글자를 뺀 글자들. 풀어쓴 한글은 모아쓴 것과, 이어 붙은 `ﬁ`는 `fi`와 같게 본다
/// (PDF에서는 어느 쪽으로 적었든 한 꼴로 읽힌다)
pub(super) fn solid(t: &str) -> Vec<char> {
    let mut out = Vec::with_capacity(t.len());
    for c in t.nfc().filter(|c| !c.is_whitespace() && !is_hidden(*c)) {
        match c {
            '\u{fb00}'..='\u{fb06}' => out.extend(std::iter::once(c).nfkc()),
            c => out.push(c),
        }
    }
    out
}

/// 찾을 한 줄: 글자와, 새 번호로 바뀐 자리(`None`)
pub(super) type Pattern = Vec<Option<Vec<char>>>;

pub(super) fn pattern(line: &str, top: usize, chars: fn(&str) -> Vec<char>) -> Pattern {
    cited_spans(line, top)
        .into_iter()
        .map(|s| match s {
            Span::Text(t) | Span::Url(t) | Span::Link(t, _) | Span::Code(t) => Some(chars(&t)),
            Span::Bold(_) => Some(vec![]),
            Span::Cite(..) => None,
        })
        .collect()
}

/// 조판이 영어 낱말을 나누며 넣었을 수도, 원문의 것일 수도 있는 하이픈: 줄 끝의 `-`와, PDF가 이 글자로 적은 것
/// (두 하이픈이 글꼴의 같은 그림을 써서 먼저 나온 쪽으로 읽힌다). 원문에 있으면 맞추고 없으면 지나간다
pub(super) const BREAK: char = '\u{ad}';

/// `at`부터 `want`가 이어지면 끝난 자리
pub(super) fn run_of(stream: &[char], mut at: usize, want: &[char]) -> Option<usize> {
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
pub(super) fn follow(stream: &[char], at: usize, line: &[Option<Vec<char>>]) -> Vec<usize> {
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
pub(super) fn audit_stream(
    own: &[Line],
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
    let lines: Vec<_> = own.iter().map(|l| l.pattern(top, solid)).collect();
    let extra: Vec<_> = added.iter().map(|l| vec![Some(solid(l))]).collect();
    let mut a = Audit {
        sentences: words(own),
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
            a.changed += count(&line.text);
            a.examples.push(short(&line.text));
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
pub(super) fn audit(own: &[Line], top: usize, added: &[String], result: &[String]) -> Audit {
    let mut a = Audit {
        sentences: words(own),
        ..Default::default()
    };
    let chars = |l: &str| l.chars().collect::<Vec<char>>();
    let lines = |v: &[String]| -> Vec<String> {
        v.iter()
            .map(|l| seen(l))
            .filter(|l| !l.is_empty())
            .collect()
    };
    let (added, result) = (lines(added), lines(result));
    let own: Vec<Line> = own
        .iter()
        .map(|l| Line {
            text: seen(&l.text),
            code: l.code,
        })
        .filter(|l| !l.text.is_empty())
        .collect();
    let own_p: Vec<Pattern> = own.iter().map(|l| l.pattern(top, chars)).collect();
    let own: Vec<String> = own.into_iter().map(|l| l.text).collect();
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
