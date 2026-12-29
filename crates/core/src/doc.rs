//! 본문(글자 그대로의 txt)을 형식으로 바꾸기 위한 구조로 읽는다. 변환(11-4)이 쓴다.
//!
//! 사용자가 분명히 표시한 것만 구조로 본다: `# 제목`(셋까지), `- 목록`, 블록 자리 줄, `[1] 제목, 주소`가 이어진 출처 목록,
//! 울타리(```)로 감싼 코드, `> 인용문`, 줄 속의 `[글](주소)`, `**굵게**`, 역따옴표 하나로 감싼 코드.
//! "1. 서론" 같은 줄이나 `*별표 하나*`는 짐작하지 않고 글자 그대로 둔다. 문장은 어디서도 고치지 않는다.

use std::collections::HashSet;

/// 출처 목록 바로 위에 있으면 목록의 제목으로 보는 말
const REF_TITLES: &[&str] = &[
    "참고문헌",
    "참고 문헌",
    "참고자료",
    "참고 자료",
    "출처",
    "References",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    /// 1에서 3
    Heading(usize, String),
    /// 문단. 줄바꿈은 줄로 나뉜 채 남는다
    Para(Vec<String>),
    List(Vec<String>),
    /// `> `로 적은 인용문. 빈 줄(`>`만 있는 줄)은 문단을 가른다
    Quote(Vec<String>),
    /// 울타리로 감싼 코드: 언어 이름(없으면 빈 글)과 적은 그대로의 줄
    Code(String, Vec<String>),
    /// 블록 자리 줄의 번호
    Block(i64),
    Refs {
        /// 사용자가 목록 위에 적은 제목
        title: Option<String>,
        /// 번호와 글. 번호는 1부터 이어진다
        items: Vec<(usize, String)>,
    },
}

/// 글 한 줄의 조각
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Span {
    Text(String),
    /// `[1]`, `[1, 3]`, `[2-4]`
    /// 적은 그대로와, 읽은 번호
    Cite(String, Vec<usize>),
    Url(String),
    /// `[글](주소)`
    Link(String, String),
    /// 역따옴표 하나로 감싼 코드. 안의 것은 모두 글자 그대로다
    Code(String),
    /// `**`: 여기서부터 굵게(참), 여기까지(거짓). 늘 짝이 맞는다
    Bold(bool),
}

/// 블록 자리 줄이면 블록 번호
/// 화면(`block-mark.ts`의 `MARKER`)과 같은 규칙: 줄 전체가 정확히 `[[블록 N]]`(N은 0으로 시작하지 않는 숫자).
/// 앞뒤 공백, `+3`, `03`은 자리 줄이 아니다(화면이 글로 보이는 줄을 앱이 블록으로 세지 않게)
pub fn marker_id(line: &str) -> Option<i64> {
    let n = line.strip_prefix("[[블록 ")?.strip_suffix("]]")?;
    if n.is_empty() || n.starts_with('0') || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    n.parse().ok()
}

/// `[…]` 안이 출처 번호인가: `1`, `1, 3`, `1-3`, `1–3`, `^1`. 범위는 펼친다(많아야 50개)
pub fn citation_numbers(inner: &str) -> Option<Vec<usize>> {
    let mut out = Vec::new();
    for part in inner.split(',') {
        let part = part.trim().trim_start_matches('^').trim();
        let range: Vec<&str> = part
            .split(['-', '\u{2013}', '\u{2014}', '~'])
            .map(str::trim)
            .collect();
        match range.as_slice() {
            [n] => out.push(n.parse::<usize>().ok()?),
            [a, b] => {
                let (a, b) = (a.parse::<usize>().ok()?, b.parse::<usize>().ok()?);
                if b < a || b - a > 50 {
                    return None;
                }
                out.extend(a..=b);
            }
            _ => return None,
        }
    }
    Some(out)
}

/// 글에 단 출처 번호 하나. `at`은 대괄호까지의 자리(바이트)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mark {
    pub at: std::ops::Range<usize>,
    pub numbers: Vec<usize>,
}

/// 글의 출처 번호들. 코드 속의 대괄호(`arr[1]`)는 뺀다.
///
/// 코드로 보는 것: 울타리와 역따옴표 안, 배열처럼 쓴 이름에 붙은 번호. 영어 글의 `BERT[1]`도 같은 꼴이라 이름만으로는 정하지 않고,
/// 이 글이나 `around`(고칠 글, 쓰는 곳)에서 그 이름을 `arr[0]`, `arr[i]`처럼 쓴 적이 있거나 뒤에 `=`, `.name`이 이어질 때만 코드로 본다.
/// 모르겠으면 출처 번호다: 확인하지 않은 출처가 그냥 지나가는 것보다 낫다
pub fn marks(text: &str, around: &str) -> Vec<Mark> {
    let inside = code_ranges(text);
    let arrays: HashSet<&str> = brackets(text)
        .chain(brackets(around))
        .filter_map(array)
        .collect();
    brackets(text)
        .filter(|b| !inside.iter().any(|r| r.contains(&b.at.start)))
        .filter(|b| b.name.is_empty() || !(arrays.contains(b.name) || code_follows(b.rest)))
        .filter_map(|b| {
            Some(Mark {
                numbers: citation_numbers(b.inner)?,
                at: b.at,
            })
        })
        .collect()
}

/// 출처 번호마다 `f`가 준 글로 바꾼다. `f`는 바꿀 글(대괄호까지)과 번호를 받는다
pub fn replace_marks(
    text: &str,
    around: &str,
    mut f: impl FnMut(&str, &[usize]) -> String,
) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for m in marks(text, around) {
        out.push_str(&text[at..m.at.start]);
        at = m.at.end;
        out.push_str(&f(&text[m.at], &m.numbers));
    }
    out.push_str(&text[at..]);
    out
}

struct Bracket<'a> {
    at: std::ops::Range<usize>,
    inner: &'a str,
    /// 바로 앞에 붙은 영문 이름(`arr`). 없으면 빈 글
    name: &'a str,
    rest: &'a str,
}

/// 한 줄 안에서 닫히고 속에 대괄호가 없는 `[…]`
fn brackets(text: &str) -> impl Iterator<Item = Bracket<'_>> {
    text.match_indices('[').filter_map(|(i, _)| {
        let after = &text[i + 1..];
        let end = after.find(['[', ']', '\n'])?;
        let rest = after[end..].strip_prefix(']')?;
        let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
        let name = &text[text[..i].trim_end_matches(word).len()..i];
        Some(Bracket {
            at: i..i + end + 2,
            inner: &after[..end],
            name: if name.starts_with(|c: char| c.is_ascii_digit()) {
                ""
            } else {
                name
            },
            rest,
        })
    })
}

/// 배열처럼 쓴 이름: `arr[0]`, `arr[i]`, `arr[n-1]`, `arr[1:3]`. `word[a]` 같은 각주 글자는 아니다
fn array<'a>(b: Bracket<'a>) -> Option<&'a str> {
    let base = b.inner.split(['+', '-']).next().unwrap_or("").trim();
    let slice = b.inner.contains(':') && b.inner.bytes().all(|c| c.is_ascii_digit() || c == b':');
    let index = b.inner == "0"
        || slice
        || ["i", "j", "k", "n", "x", "y", "idx", "index", "key"].contains(&base);
    (!b.name.is_empty() && index).then_some(b.name)
}

/// `arr[1] = 5`, `arr[1].name`
fn code_follows(rest: &str) -> bool {
    let line = rest.trim_start_matches(' ');
    let field = rest
        .strip_prefix('.')
        .is_some_and(|r| r.starts_with(|c: char| c.is_ascii_lowercase() || c == '_'));
    line.starts_with('=') || line.starts_with("+=") || line.starts_with("-=") || field
}

/// 울타리 안과 역따옴표 하나로 감싼 코드의 자리(바이트)
fn code_ranges(text: &str) -> Vec<std::ops::Range<usize>> {
    let fences = code_fences(text);
    let mut out = Vec::new();
    let mut start = 0;
    for (n, line) in text.split('\n').enumerate() {
        if fences.iter().any(|(a, b)| (*a..*b).contains(&n)) {
            out.push(start..start + line.len());
        } else {
            let mut i = 0;
            while let Some(at) = line[i..].find('`').map(|p| i + p) {
                let len =
                    code(&line[at..], line[..at].chars().next_back()).map_or(1, |t| t.len() + 2);
                out.push(start + at..start + at + len);
                i = at + len;
            }
        }
        start += line.len() + 1;
    }
    out
}

/// 숫자뿐인 대괄호 가운데 출처 번호일 수 없는 것을 거른다: `[0]`, `[+5]`, `[007]`, `[1,000]`
fn looks_cited(inner: &str) -> bool {
    let groups: Vec<&str> = inner.split(',').collect();
    let thousands = groups.len() > 1
        && groups[1..]
            .iter()
            .all(|g| g.len() == 3 && g.bytes().all(|b| b.is_ascii_digit()));
    let mut numbers = inner
        .split(|c: char| !c.is_ascii_digit())
        .filter(|n| !n.is_empty());
    !thousands
        && !inner.contains('+')
        && numbers.all(|n| !n.starts_with('0') || (n.len() == 2 && n != "00"))
}

pub fn heading(line: &str) -> Option<(usize, &str)> {
    let level = line.bytes().take_while(|b| *b == b'#').count();
    let text = line[level..].strip_prefix(' ')?.trim();
    ((1..=3).contains(&level) && !text.is_empty()).then_some((level, text))
}

pub fn list_item(line: &str) -> Option<&str> {
    line.strip_prefix("- ")
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// `i`번째 줄이 인용문이면 그 글. `>`만 있는 줄은 인용문에 이어질 때만 인용문의 빈 줄이다
pub fn quoted<'a>(lines: &[&'a str], i: usize) -> Option<&'a str> {
    let text = |l: &'a str| {
        let t = l.strip_prefix("> ").map(str::trim);
        t.filter(|t| !t.is_empty())
    };
    let line = lines[i].trim_end();
    if line != ">" {
        return text(line);
    }
    let before = lines[..i].iter().rev().find(|l| l.trim_end() != ">")?;
    text(before.trim_end()).map(|_| "")
}

/// `[1] 글` 꼴의 출처 줄
pub fn numbered(line: &str) -> Option<(usize, String)> {
    let (n, text) = line.trim().strip_prefix('[')?.split_once("] ")?;
    if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) || text.trim().is_empty() {
        return None;
    }
    Some((n.parse().ok()?, text.trim().to_string()))
}

/// 출처 목록 위에 적은 제목인가("참고문헌", "# 출처")
pub fn is_refs_title(line: &str) -> bool {
    refs_title(line).is_some()
}

fn refs_title(line: &str) -> Option<String> {
    let t = heading(line).map_or(line.trim(), |(_, t)| t);
    REF_TITLES.contains(&t).then(|| t.to_string())
}

/// 출처 목록인가: 줄마다 `[1]`, `[2]` …로 이어진다. 한 줄뿐이면 주소로 끝나야 한다("[1] 이 말은"으로 시작한 문단일 수 있다)
fn refs(lines: &[&str]) -> Option<Vec<(usize, String)>> {
    let items: Vec<_> = lines.iter().map(|l| numbered(l)).collect::<Option<_>>()?;
    let in_order = items.iter().enumerate().all(|(i, (n, _))| *n == i + 1);
    let sure = items.len() > 1
        || items.first().is_some_and(|(_, t)| {
            t.split_whitespace()
                .last()
                .is_some_and(|w| url_len(w) == Some(w.len()))
        });
    (in_order && sure).then_some(items)
}

pub fn parse(doc: &str) -> Vec<Part> {
    parse_lines(doc).into_iter().map(|(_, p)| p).collect()
}

/// 울타리를 여는 줄이면 길이와 언어 이름. 이름이 한 낱말이 아니면("```이건 그냥 글") 울타리가 아니다
fn fence(line: &str) -> Option<(usize, &str)> {
    let n = line.bytes().take_while(|b| *b == b'`').count();
    let lang = line[n..].trim();
    let named = lang.len() <= 30
        && lang
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+-#._,".contains(&b));
    (n >= 3 && named).then_some((n, lang))
}

/// 코드가 있는 곳: 여는 줄과 닫는 줄(0부터). 닫지 않은 울타리는 코드가 아니다(뒤의 글을 모두 삼키지 않게)
pub fn code_fences(doc: &str) -> Vec<(usize, usize)> {
    let lines: Vec<&str> = doc.lines().collect();
    let mut out = Vec::new();
    // 같은 길이로 닫는 줄을 못 찾았으면 뒤에서도 없다. 다시 찾지 않는다
    let mut open_at_least = usize::MAX;
    let mut i = 0;
    while i < lines.len() {
        if let Some((n, _)) = fence(lines[i])
            && n < open_at_least
        {
            let closes = |l: &&str| fence(l).is_some_and(|(m, lang)| m >= n && lang.is_empty());
            match lines[i + 1..].iter().position(closes) {
                Some(k) => {
                    out.push((i, i + 1 + k));
                    i += 1 + k;
                }
                None => open_at_least = n,
            }
        }
        i += 1;
    }
    out
}

/// 덩이마다 시작한 줄(0부터)과 함께
pub fn parse_lines(doc: &str) -> Vec<(usize, Part)> {
    let mut out = Vec::new();
    let mut chunk: Vec<&str> = Vec::new();
    let mut n = 0;
    let mut fences = code_fences(doc).into_iter().peekable();
    let mut lines = doc.lines();
    while let Some(line) = lines.next() {
        if let Some((open, close)) = fences.next_if(|f| f.0 == n) {
            flush(&mut chunk, n, &mut out);
            let lang = fence(line).map_or("", |f| f.1).to_string();
            let code = lines.by_ref().take(close - open - 1);
            let code = code.map(String::from).collect();
            lines.next();
            out.push((n, Part::Code(lang, code)));
            n = close + 1;
            continue;
        }
        let line = line.trim_end();
        let block = marker_id(line);
        if block.is_some() || line.trim().is_empty() {
            flush(&mut chunk, n, &mut out);
            out.extend(block.map(|b| (n, Part::Block(b))));
        } else {
            chunk.push(line);
        }
        n += 1;
    }
    flush(&mut chunk, n, &mut out);
    out
}

/// `end`는 덩이 바로 다음 줄
fn flush(chunk: &mut Vec<&str>, end: usize, out: &mut Vec<(usize, Part)>) {
    let mut lines = std::mem::take(chunk);
    // 목록 제목이 같은 덩이의 첫 줄에 있을 수도, 바로 앞 문단일 수도 있다
    let named = refs_title;
    // 출처 목록 바로 다음 줄이나 앞 줄에 빈 줄 없이 이어 쓴 글: 목록은 목록이다
    let runs = |l: &&&str| numbered(l).is_some();
    let head = lines.iter().take_while(runs).count();
    let tail = lines.len() - lines.iter().rev().take_while(runs).count();
    let cut = if head > 0 && head < lines.len() && refs(&lines[..head]).is_some() {
        head
    } else if tail > 0
        && tail < lines.len()
        && named(lines[tail - 1]).is_none()
        && refs(&lines[tail..]).is_some()
    {
        tail
    } else {
        0
    };
    if cut > 0 {
        let mut rest = lines.split_off(cut);
        let mid = end - rest.len();
        flush(&mut lines, mid, out);
        flush(&mut rest, end, out);
        return;
    }
    // 제목을 단 목록은 줄 사이에 빈 줄이 있어도 하나다
    if let Some((
        _,
        Part::Refs {
            title: Some(_),
            items,
        },
    )) = out.last_mut()
        && let Some(more) = lines
            .iter()
            .map(|l| numbered(l))
            .collect::<Option<Vec<_>>>()
        && !more.is_empty()
        && more
            .iter()
            .zip(items.len() + 1..)
            .all(|((n, _), i)| *n == i)
    {
        items.extend(more);
        return;
    }
    if lines.len() > 1
        && let Some(title) = named(lines[0])
        && let Some(items) = refs(&lines[1..])
    {
        let title = Some(title);
        out.push((end - lines.len(), Part::Refs { title, items }));
        return;
    }
    let title = match out.last().map(|(_, p)| p) {
        Some(Part::Heading(_, t)) => named(t),
        Some(Part::Para(p)) if p.len() == 1 => named(&p[0]),
        _ => None,
    };
    let first = |l: &[&str]| match l {
        [l] if title.is_some() => numbered(l).filter(|(n, _)| *n == 1).map(|i| vec![i]),
        _ => None,
    };
    if !lines.is_empty()
        && let Some(items) = refs(&lines).or_else(|| first(&lines))
    {
        if title.is_some() {
            out.pop();
        }
        out.push((end - lines.len(), Part::Refs { title, items }));
        return;
    }
    while !lines.is_empty() {
        let at = end - lines.len();
        if let Some((level, text)) = heading(lines[0]) {
            out.push((at, Part::Heading(level, text.to_string())));
            lines.remove(0);
            continue;
        }
        let quotes = (0..lines.len()).map_while(|i| quoted(&lines, i));
        let mut quotes: Vec<String> = quotes.map(String::from).collect();
        if !quotes.is_empty() {
            lines.drain(..quotes.len());
            while quotes.last().is_some_and(String::is_empty) {
                quotes.pop();
            }
            out.push((at, Part::Quote(quotes)));
            continue;
        }
        let listed = list_item(lines[0]).is_some();
        let n = (0..lines.len())
            .take_while(|i| {
                let l = lines[*i];
                heading(l).is_none()
                    && list_item(l).is_some() == listed
                    && quoted(&lines, *i).is_none()
            })
            .count();
        let part: Vec<&str> = lines.drain(..n).collect();
        let part = if listed {
            Part::List(
                part.iter()
                    .filter_map(|l| list_item(l))
                    .map(String::from)
                    .collect(),
            )
        } else {
            Part::Para(part.iter().map(|l| l.trim().to_string()).collect())
        };
        out.push((at, part));
    }
}

/// `s`가 http(s) 주소로 시작하면 그 길이(바이트). 뒤에 붙은 구두점과 조사("…/a를")는 뺀다
fn url_len(s: &str) -> Option<usize> {
    let scheme = ["https://", "http://"]
        .into_iter()
        .find(|p| s.starts_with(p))?;
    let stop = |c: char| "<>\"'`[]".contains(c);
    let mut end = s
        .find(|c: char| !c.is_ascii_graphic() || stop(c))
        .unwrap_or(s.len());
    // 백과의 주소처럼 한글이 든 주소(`…/wiki/한국`). 주소에 바로 붙은 조사(`a.kr/x를`)는 주소가 아니다
    let whole = address_end(s);
    let more = &s[end..whole];
    // `…/wiki/BTS의_역사`: 조사 뒤에는 밑줄이 오지 않는다
    let goes_on = s[..end].ends_with(['/', '=', '_', '-', '(']) || more.contains(['_', '%']);
    if s[scheme.len()..end].matches('/').count() > 1
        && s[end..].starts_with(|c: char| c.is_alphanumeric())
        && goes_on
        && !more.contains("://")
    {
        end = whole;
    }
    let mut url = trim_address(&s[..end]);
    // `…/배_(과일)를`
    if let Some(p) = url.rfind(')')
        && url[p + 1..]
            .chars()
            .all(|c| !c.is_ascii() && c.is_alphabetic())
    {
        url = trim_address(&url[..=p]);
    }
    (url.len() > scheme.len()).then_some(url.len())
}

/// 한글까지 넣어 주소가 이어질 수 있는 데까지(바이트)
fn address_end(s: &str) -> usize {
    s.find(|c: char| !(c.is_ascii_graphic() || c.is_alphanumeric()) || "<>\"'`[]".contains(c))
        .unwrap_or(s.len())
}

/// 글 속의 웹 주소들의 자리(바이트). 주소 속의 괄호와 한글은 남기고, 뒤에 붙은 구두점과 조사는 뺀다
pub fn addresses(text: &str) -> impl Iterator<Item = std::ops::Range<usize>> + '_ {
    let mut at = 0;
    std::iter::from_fn(move || {
        loop {
            let start = at + text[at..].find("http")?;
            let rest = &text[start..];
            let Some(scheme) = ["https://", "http://"]
                .iter()
                .find(|p| rest.starts_with(**p))
            else {
                at = start + 4;
                continue;
            };
            // `https://한글.kr`처럼 이름부터 한글이면 이어지는 데까지
            let len =
                url_len(rest).unwrap_or_else(|| trim_address(&rest[..address_end(rest)]).len());
            at = start + len.max(scheme.len());
            if len > scheme.len() {
                return Some(start..start + len);
            }
        }
    })
}

/// 주소 뒤에 붙은 구두점과 짝이 맞지 않는 닫는 괄호를 뺀다
pub fn trim_address(mut url: &str) -> &str {
    loop {
        let cut = url.trim_end_matches(['.', ',', ';', ':', '!', '?']);
        // 괄호로 감싼 주소의 닫는 괄호. 주소 안에서 연 괄호는 남긴다
        let cut = if cut.ends_with(')') && cut.matches(')').count() > cut.matches('(').count() {
            &cut[..cut.len() - 1]
        } else {
            cut
        };
        if cut.len() == url.len() {
            return url;
        }
        url = cut;
    }
}

/// `s`가 `[글](주소)`로 시작하면 글, 주소, 길이(바이트). 글 안에 대괄호가 있거나 주소가 웹 주소답지 않으면 글자 그대로 둔다
fn link(s: &str) -> Option<(&str, &str, usize)> {
    let (label, rest) = s.strip_prefix('[')?.split_once(']')?;
    if label.is_empty() || label.contains('[') || label.trim() != label {
        return None;
    }
    let rest = rest.strip_prefix('(')?;
    let mut depth = 0;
    let end = rest.find(|c: char| {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        depth < 0 || c.is_whitespace() || c.is_control() || "<>\"`".contains(c)
    })?;
    let url = &rest[..end];
    (rest[end..].starts_with(')') && is_address(url))
        .then(|| (label, url, label.len() + url.len() + 4))
}

/// `s`가 역따옴표 하나로 감싼 코드로 시작하면 안의 글. 바로 앞의 글자 `before`도 본다
fn code(s: &str, before: Option<char>) -> Option<&str> {
    let (inner, rest) = s.strip_prefix('`')?.split_once('`')?;
    let whole = before != Some('`') && !rest.starts_with('`');
    (whole && !inner.is_empty() && inner.trim() == inner).then_some(inner)
}

/// `line[i..]`가 `**굵게**`로 시작하면 닫는 `**`의 자리. 곱하기나 거듭제곱(`2**3`), 별표 셋은 아니다
fn bold(line: &str, i: usize) -> Option<usize> {
    let word = |a: Option<char>, b: Option<char>| {
        let ascii = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric());
        ascii(a) && ascii(b)
    };
    let edge = |c: Option<char>| c.is_none_or(|c| c == '*' || c.is_whitespace());
    let before = |at: usize| line[..at].chars().next_back();
    let after = |at: usize| line[at..].chars().next();
    if !line[i..].starts_with("**")
        || before(i) == Some('*')
        || edge(after(i + 2))
        || word(before(i), after(i + 2))
    {
        return None;
    }
    let mut at = i + 2;
    while let Some(c) = after(at) {
        let rest = &line[at..];
        if rest.starts_with("**") {
            let closes =
                !edge(before(at)) && after(at + 2) != Some('*') && !word(before(at), after(at + 2));
            return closes.then_some(at);
        }
        // 코드와 주소 속의 별표는 닫는 표시가 아니다
        at += match c {
            '`' => code(rest, before(at)).map_or(1, |t| t.len() + 2),
            '[' if before(at) != Some('!') => link(rest).map_or(1, |l| l.2),
            c => c.len_utf8(),
        };
    }
    None
}

/// 고리로 걸어도 되는 웹 주소인가
fn is_address(url: &str) -> bool {
    let Some(rest) = ["https://", "http://"]
        .iter()
        .find_map(|p| url.strip_prefix(p))
    else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let (name, port) = host.split_once(':').unwrap_or((host, "80"));
    name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
        && port.parse::<u16>().is_ok()
        && url.len() <= 600
        && url.matches('#').count() < 2
}

/// 읽는 사람에게 보이는 글: `[글](주소)`는 글만, `**`와 역따옴표는 뺀다
pub fn shown(line: &str) -> String {
    let one = |s| match s {
        Span::Text(t) | Span::Url(t) | Span::Cite(t, _) | Span::Link(t, _) | Span::Code(t) => t,
        Span::Bold(_) => String::new(),
    };
    spans(line).into_iter().map(one).collect()
}

impl Span {
    /// 적은 그대로의 길이(바이트)
    pub fn size(&self) -> usize {
        match self {
            Span::Text(t) | Span::Url(t) | Span::Cite(t, _) => t.len(),
            Span::Link(t, u) => t.len() + u.len() + 4,
            Span::Code(t) => t.len() + 2,
            Span::Bold(_) => 2,
        }
    }
}

pub fn spans(line: &str) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::new();
    let mut text = String::new();
    let mut i = 0;
    // 열린 `**`가 닫히는 자리. 그 안의 것은 그 앞에서 끝난다
    let mut close: Option<usize> = None;
    while let Some(c) = line[i..].chars().next() {
        let rest = &line[i..close.unwrap_or(line.len())];
        let found = if close == Some(i) {
            close = None;
            Some((Span::Bold(false), 2))
        } else if c == '*' && close.is_none() {
            close = bold(line, i);
            close.map(|_| (Span::Bold(true), 2))
        } else if c == '`' {
            code(rest, line[..i].chars().next_back())
                .map(|t| (Span::Code(t.to_string()), t.len() + 2))
        } else if c == '[' {
            let cite = rest.find(']').and_then(|close| {
                let inner = &rest[1..close];
                let ns = citation_numbers(inner).filter(|_| looks_cited(inner))?;
                Some((Span::Cite(rest[..=close].to_string(), ns), close + 1))
            });
            // `![그림](주소)`은 고리가 아니다
            cite.or_else(|| {
                let (t, u, n) = link(rest).filter(|_| !line[..i].ends_with('!'))?;
                Some((Span::Link(t.into(), u.into()), n))
            })
        } else if c == 'h' {
            url_len(rest).map(|n| (Span::Url(rest[..n].to_string()), n))
        } else {
            None
        };
        match found {
            Some((span, n)) => {
                if !text.is_empty() {
                    out.push(Span::Text(std::mem::take(&mut text)));
                }
                out.push(span);
                i += n;
            }
            None => {
                text.push(c);
                i += c.len_utf8();
            }
        }
    }
    if !text.is_empty() {
        out.push(Span::Text(text));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn code_brackets_are_not_citations() {
        let nums = |text: &str, around: &str| -> Vec<usize> {
            marks(text, around)
                .into_iter()
                .flat_map(|m| m.numbers)
                .collect()
        };
        for code in [
            "`arr[1]`은 둘째다",
            "arr[0]과 arr[1]을 바꾼다",
            "for i: sum += arr[i]\n다음은 arr[2]다",
            "arr[1] = 5",
            "users[1].name을 읽는다",
            "```\narr[1]\n[2]\n```",
            "s[1:3]과 s[2]",
        ] {
            assert_eq!(nums(code, ""), [0; 0], "{code}");
        }
        assert_eq!(nums("arr[1]을 읽는다", "arr[0], arr[1]"), [0; 0]);
        // 영어 글의 인용, 역따옴표 밖의 번호, 각주 글자, 홀로 쓴 0은 그대로 출처 번호로 본다
        for (cited, want) in [
            ("BERT[1] and GPT-4[2].", vec![1, 2]),
            ("`arr[1]`은 둘째다[2].", vec![2]),
            ("BERT[a] and BERT[1]", vec![1]),
            ("arr[0]은 처음이다[1].", vec![1]),
            ("그늘은 2.3도 낮다[1, 3][0]", vec![1, 3, 0]),
            ("닫지 않은 `코드[1]", vec![1]),
            ("[가 [1]", vec![1]),
        ] {
            assert_eq!(nums(cited, ""), want, "{cited}");
        }
        let got = replace_marks("가[1] `a[1]` 나[2, 3]", "", |raw, ns| {
            format!("<{raw}{}>", ns.len())
        });
        assert_eq!(got, "가<[1]1> `a[1]` 나<[2, 3]2>");
    }

    #[test]
    fn only_marked_structure_is_read() {
        let doc = "# 서론\n첫 문장이다.\n둘째 줄이다.\n\n1. 번호는 글자 그대로\n\n- 하나\n- 둘\n끝 문장.\n[[블록 3]]\n#태그 아님\n\n#### 넷은 제목 아님";
        assert_eq!(
            parse(doc),
            [
                Part::Heading(1, "서론".into()),
                Part::Para(s(&["첫 문장이다.", "둘째 줄이다."])),
                Part::Para(s(&["1. 번호는 글자 그대로"])),
                Part::List(s(&["하나", "둘"])),
                Part::Para(s(&["끝 문장."])),
                Part::Block(3),
                Part::Para(s(&["#태그 아님"])),
                Part::Para(s(&["#### 넷은 제목 아님"])),
            ]
        );
        let lines: Vec<usize> = parse_lines(doc).iter().map(|p| p.0).collect();
        assert_eq!(lines, [0, 1, 4, 6, 8, 9, 10, 12]);
    }

    #[test]
    fn fenced_code_is_kept_as_written() {
        let code = |lang: &str, l: &[&str]| Part::Code(lang.into(), s(l));
        let doc = "앞 글\n```rust\n# 제목 아님\n\n    [1] a, https://a.kr  \n[[블록 3]]\n```\n뒤 글\n\n````\n```\n````";
        assert_eq!(
            parse_lines(doc),
            [
                (0, Part::Para(s(&["앞 글"]))),
                (
                    1,
                    code(
                        "rust",
                        &["# 제목 아님", "", "    [1] a, https://a.kr  ", "[[블록 3]]"]
                    )
                ),
                (7, Part::Para(s(&["뒤 글"]))),
                (9, code("", &["```"])),
            ]
        );
        // 닫지 않았거나 울타리가 아닌 것은 글이다
        for not in [
            "```\n글",
            "```이건 글\n```",
            "``\n글\n``",
            "가 ```\n글\n```",
        ] {
            let codes = parse(not).iter().any(|p| matches!(p, Part::Code(..)));
            assert!(!codes, "{not}");
        }
        assert_eq!(code_fences("````\n```\n```\n끝"), [(1, 2)]);
    }

    #[test]
    fn quotes_are_marked_line_by_line() {
        let para = |l: &[&str]| Part::Para(s(l));
        let quote = |l: &[&str]| Part::Quote(s(l));
        let doc = "앞 글\n> 첫 줄\n> 둘째 줄[1]\n>\n>  \n> # 셋째\n>\n이어 쓴 글\n\n> 따로";
        assert_eq!(
            parse_lines(doc),
            [
                (0, para(&["앞 글"])),
                (1, quote(&["첫 줄", "둘째 줄[1]", "", "", "# 셋째"])),
                (7, para(&["이어 쓴 글"])),
                (9, quote(&["따로"])),
            ]
        );
        for not in [">", ">\n> ", ">글", " > 글", "3 > 2", "글\n>"] {
            let any = parse(not).iter().any(|p| matches!(p, Part::Quote(_)));
            assert!(!any, "{not:?}");
        }
    }

    #[test]
    fn bold_and_code_in_a_line() {
        let text = |t: &str| Span::Text(t.into());
        let code = |t: &str| Span::Code(t.into());
        assert_eq!(
            spans("이 **말[1]은 `a**b`와 https://a.kr**은 `**x** [1]`다."),
            [
                text("이 "),
                Span::Bold(true),
                text("말"),
                Span::Cite("[1]".into(), vec![1]),
                text("은 "),
                code("a**b"),
                text("와 "),
                Span::Url("https://a.kr".into()),
                Span::Bold(false),
                text("은 "),
                code("**x** [1]"),
                text("다."),
            ]
        );
        assert_eq!(shown("**가**`나`**[다](https://a.kr/**x)**"), "가나다");
        for not in [
            "2**3**4",
            "x**2 + y**",
            "**x**2",
            "f(*a, **b, **c)",
            "** 가 **",
            "**가 **",
            "***가***",
            "****",
            "**가",
            "*가*",
            "가** 나 **다",
            "``가``",
            "` 가`",
            "``",
            "`가",
            "```",
        ] {
            assert_eq!(spans(not), [text(not)]);
        }
        let line = "**가** `나` **[다](https://a.kr)**[1]";
        assert_eq!(
            spans(line).iter().map(Span::size).sum::<usize>(),
            line.len()
        );
    }

    #[test]
    fn links_need_a_label_and_a_web_address() {
        let link = |t: &str, u: &str| Span::Link(t.into(), u.into());
        let text = |t: &str| Span::Text(t.into());
        assert_eq!(
            spans("자세히는 [공식 안내](https://a.kr/x_(y)?q=한글)를 보라."),
            [
                text("자세히는 "),
                link("공식 안내", "https://a.kr/x_(y)?q=한글"),
                text("를 보라.")
            ]
        );
        assert_eq!(shown("[가](https://a.kr)와 [나](/x)"), "가와 [나](/x)");
        for not in [
            "[](https://a.kr)",
            "[가] (https://a.kr)",
            "[가](a.kr)",
            "[가](javascript:x)",
            "[가](https://)",
            "[가](https://a.kr",
            "[가](https://a.kr \"말\")",
            "![가](https://a.kr/x.png)",
            "[1](https://a.kr)",
            "[가](https://a.kr:99999)",
        ] {
            let any = spans(not).iter().any(|s| matches!(s, Span::Link(..)));
            assert!(!any, "{not}");
        }
        let line = "[가](https://a.kr) [1] https://b.kr 끝";
        assert_eq!(
            spans(line).iter().map(Span::size).sum::<usize>(),
            line.len()
        );
    }

    #[test]
    fn a_list_stays_a_list_next_to_text_and_under_a_title() {
        let list = |title: Option<&str>, items: &[&str]| Part::Refs {
            title: title.map(String::from),
            items: (1..).zip(s(items)).collect(),
        };
        // 목록 바로 다음 줄이나 앞 줄에 이어 썼다
        let doc =
            "[1] 가, https://a.kr/1\n이어 쓴 글이다.\n\n앞의 글이다[1].\n[1] 나, https://b.kr/1";
        assert_eq!(
            parse_lines(doc),
            [
                (0, list(None, &["가, https://a.kr/1"])),
                (1, Part::Para(s(&["이어 쓴 글이다."]))),
                (3, Part::Para(s(&["앞의 글이다[1]."]))),
                (4, list(None, &["나, https://b.kr/1"])),
            ]
        );
        // 제목이 있으면 주소 없는 한 줄도, 줄 사이를 띄운 것도 목록이다
        let title = Some("참고 문헌");
        assert_eq!(parse("참고 문헌\n\n[1] 가"), [list(title, &["가"])]);
        assert_eq!(
            parse("참고 문헌\n\n[1] 가\n\n[2] 나\n\n끝 글."),
            [list(title, &["가", "나"]), Part::Para(s(&["끝 글."]))]
        );
        // "[1] 이 말은"으로 시작한 문단은 글이다
        assert_eq!(
            parse("[1] 이 말은\n글이다."),
            [Part::Para(s(&["[1] 이 말은", "글이다."]))]
        );
    }

    #[test]
    fn source_lists_and_paragraphs_that_look_like_them() {
        let items = |v: &[&str]| {
            v.iter()
                .enumerate()
                .map(|(i, t)| (i + 1, t.to_string()))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            parse("## 참고 문헌\n\n[1] 가, https://a.kr/1\n[2] 나"),
            [Part::Refs {
                title: Some("참고 문헌".into()),
                items: items(&["가, https://a.kr/1", "나"])
            }]
        );
        assert_eq!(
            parse("출처\n[1] 가, https://a.kr/1"),
            [Part::Refs {
                title: Some("출처".into()),
                items: items(&["가, https://a.kr/1"])
            }]
        );
        for not in [
            "[1] 이 말은 문단의 시작이다.",
            "[2] 가, https://a.kr\n[3] 나",
            "[1] 가\n이어진 줄",
        ] {
            assert!(matches!(parse(not)[0], Part::Para(_)), "{not}");
        }
    }

    #[test]
    fn citations_and_urls_in_a_line() {
        assert_eq!(
            spans("가[1]나[2, 4-5] [확인 필요] (https://a.kr/x_(y)). http://b.kr를 [ 끝"),
            [
                Span::Text("가".into()),
                Span::Cite("[1]".into(), vec![1]),
                Span::Text("나".into()),
                Span::Cite("[2, 4-5]".into(), vec![2, 4, 5]),
                Span::Text(" [확인 필요] (".into()),
                Span::Url("https://a.kr/x_(y)".into()),
                Span::Text("). ".into()),
                Span::Url("http://b.kr".into()),
                Span::Text("를 [ 끝".into()),
            ]
        );
    }

    #[test]
    fn brackets_that_are_not_citations_stay_text() {
        for t in [
            "[1,000]",
            "[12,345,678]",
            "[0]",
            "[+5]",
            "[007]",
            "[2019-2020-2021]",
        ] {
            assert_eq!(spans(t), [Span::Text(t.into())], "{t}");
        }
        assert_eq!(spans("[01]"), [Span::Cite("[01]".into(), vec![1])]);
    }

    #[test]
    fn korean_addresses_are_whole() {
        let url = |t: &str| match &spans(t)[0] {
            Span::Url(u) => u.clone(),
            s => panic!("{s:?}"),
        };
        assert_eq!(
            url("https://ko.wikipedia.org/wiki/한국_(나라), 끝"),
            "https://ko.wikipedia.org/wiki/한국_(나라)"
        );
        assert_eq!(url("https://a.kr/x를 보라"), "https://a.kr/x");
        assert_eq!(url("https://a.kr/에서"), "https://a.kr/");
        for whole in [
            "https://ko.wikipedia.org/wiki/배_(과일)",
            "https://ko.wikipedia.org/wiki/BTS의_역사",
            "https://ko.wikipedia.org/wiki/BTS(가수)",
        ] {
            for after in ["", ".", "를 보라", ") 끝", ", 그리고"] {
                if whole.ends_with(')') || !after.starts_with('를') {
                    assert_eq!(url(&format!("{whole}{after}")), whole, "{after}");
                }
            }
        }
        let text = "(https://a.kr/x)와 https:// 와 http, https://한글.kr/가. 끝 https://b.kr/y를";
        let found: Vec<&str> = addresses(text).map(|r| &text[r]).collect();
        assert_eq!(
            found,
            ["https://a.kr/x", "https://한글.kr/가", "https://b.kr/y"]
        );
    }

    #[test]
    fn marker_must_be_the_whole_line() {
        assert_eq!(marker_id("[[블록 12]]"), Some(12));
        for no in ["[[블록 0]]", "[[블록 03]]", " [[블록 1]]", "[[블록 +3]]"] {
            assert_eq!(marker_id(no), None);
        }
    }
}
