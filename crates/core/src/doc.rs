//! 본문(글자 그대로의 txt)을 형식으로 바꾸기 위한 구조로 읽는다. 변환(11-4)이 쓴다.
//!
//! 사용자가 분명히 표시한 것만 구조로 본다: `# 제목`(셋까지), `- 목록`, 블록 자리 줄, `[1] 제목, 주소`가 이어진 출처 목록.
//! "1. 서론" 같은 줄이나 `**굵게**`는 짐작하지 않고 글자 그대로 둔다. 문장은 어디서도 고치지 않는다.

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

/// 덩이마다 시작한 줄(0부터)과 함께
pub fn parse_lines(doc: &str) -> Vec<(usize, Part)> {
    let mut out = Vec::new();
    let mut chunk: Vec<&str> = Vec::new();
    let mut n = 0;
    for line in doc.lines() {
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
        let listed = list_item(lines[0]).is_some();
        let n = lines
            .iter()
            .take_while(|l| heading(l).is_none() && list_item(l).is_some() == listed)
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
    if s[scheme.len()..end].matches('/').count() > 1
        && s[..end].ends_with(['/', '=', '_', '-'])
        && s[end..].starts_with(|c: char| c.is_alphanumeric())
    {
        end = s
            .find(|c: char| !(c.is_ascii_graphic() || c.is_alphanumeric()) || stop(c))
            .unwrap_or(s.len());
    }
    let mut url = &s[..end];
    loop {
        let cut = url.trim_end_matches(['.', ',', ';', ':', '!', '?']);
        // 괄호로 감싼 주소의 닫는 괄호. 주소 안에서 연 괄호는 남긴다
        let cut = if cut.ends_with(')') && cut.matches(')').count() > cut.matches('(').count() {
            &cut[..cut.len() - 1]
        } else {
            cut
        };
        if cut.len() == url.len() {
            break;
        }
        url = cut;
    }
    (url.len() > scheme.len()).then_some(url.len())
}

pub fn spans(line: &str) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::new();
    let mut text = String::new();
    let mut i = 0;
    while let Some(c) = line[i..].chars().next() {
        let rest = &line[i..];
        let found = if c == '[' {
            rest.find(']').and_then(|close| {
                let inner = &rest[1..close];
                let ns = citation_numbers(inner).filter(|_| looks_cited(inner))?;
                Some((Span::Cite(rest[..=close].to_string(), ns), close + 1))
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
    }

    #[test]
    fn marker_must_be_the_whole_line() {
        assert_eq!(marker_id("[[블록 12]]"), Some(12));
        for no in ["[[블록 0]]", "[[블록 03]]", " [[블록 1]]", "[[블록 +3]]"] {
            assert_eq!(marker_id(no), None);
        }
    }
}
