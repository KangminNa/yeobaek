//! 글을 조각([`Out`])으로 읽는다: 문단, 목록, 출처 번호, 블록. 형식마다 다르게 그리는 일은 하지 않는다.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use yeobaek_brain::block::{BlockKind, picture_ext, picture_mime};
use yeobaek_core::doc::{self, Part, Span};
use yeobaek_core::text::one_line;

use super::paper;
use super::{BlockIn, Built, Figure, Format, Inline, Out, Pic, is_web, picture_size, short};

/// 사용자가 적지 않았을 때 출처 목록의 제목
pub(super) fn ref_title(format: Format) -> &'static str {
    match format {
        Format::Acm | Format::Ieee => "References",
        Format::Kcc => "참고 문헌",
        _ => "참고 자료",
    }
}

/// 같은 출처 줄인가. 주소 끝의 `/`만 봐준다
pub(super) fn same_ref(a: &str, b: &str) -> bool {
    a.trim_end_matches('/') == b.trim_end_matches('/')
}

/// 줄을 읽되, 어느 목록에도 없는 번호(`top`보다 큰 것)가 든 대괄호는 출처 표시가 아니라 글자다(`[2019-2023]`)
pub(super) fn cited_spans(line: &str, top: usize) -> Vec<Span> {
    doc::spans(line)
        .into_iter()
        .map(|s| match s {
            Span::Cite(raw, ns) if ns.iter().any(|n| *n > top) => Span::Text(raw),
            s => s,
        })
        .collect()
}

/// 가장 긴 출처 목록의 줄 수. 목록의 번호는 1부터 이어진다
pub(super) fn top_number<'a>(parts: impl IntoIterator<Item = &'a Part>) -> usize {
    let len = |p: &Part| match p {
        Part::Refs { items, .. } => items.len(),
        _ => 0,
    };
    parts.into_iter().map(len).max().unwrap_or(0)
}

/// 흩어진 출처 목록과 번호를 하나로 잇는다. 번호는 본문에서 처음 부른 차례
pub(super) struct Refs<'a> {
    parts: &'a [(usize, Part)],
    /// 덩이마다 그 글을 넣은 요청. 목록이 달린 요청만 있다(손으로 쓴 글과 출처 없는 글은 없음)
    owner: Vec<Option<i64>>,
    /// 목록이 있는 덩이의 차례와 줄
    lists: Vec<(usize, &'a [(usize, String)])>,
    top: usize,
    /// 새 목록. 줄이 통째로 같을 때만([`same_ref`]) 하나로 합친다(주소가 같아도 쪽수가 다를 수 있다)
    order: Vec<String>,
    cited: BTreeSet<usize>,
    renumbered: usize,
    links: usize,
    bolds: usize,
    codes: usize,
    /// 맞는 출처가 없는 표시: 적은 그대로, 번호, 그 줄
    unknown: Vec<(String, Vec<usize>, String)>,
    /// 앱이 넣은 글과 손으로 쓴 글이 섞인 덩이
    mixed: Vec<bool>,
    /// 손으로 쓴 글의 번호를 넣은 글의 출처로 이은 곳
    guessed: Vec<String>,
}

impl<'a> Refs<'a> {
    pub(super) fn new(
        text: &str,
        lines: &'a [(usize, Part)],
        made: &[(usize, i64, usize)],
    ) -> Self {
        Refs {
            parts: lines,
            owner: owners(lines, made),
            lists: lines
                .iter()
                .enumerate()
                .filter_map(|(i, (_, p))| match p {
                    Part::Refs { items, .. } => Some((i, items.as_slice())),
                    _ => None,
                })
                .collect(),
            top: top_number(lines.iter().map(|l| &l.1)),
            order: vec![],
            cited: BTreeSet::new(),
            renumbered: 0,
            links: 0,
            bolds: 0,
            codes: 0,
            unknown: vec![],
            mixed: mixed(text, lines, made),
            guessed: vec![],
        }
    }

    /// `at`번째 덩이에서 부른 `n`. 앱이 넣은 글이면 함께 넣은 목록, 아니면 바로 아래의 목록, 그다음은 손으로 단 목록이다
    /// (앱이 넣은 글과 그 목록이 내 글과 내 참고 문헌 사이에 있어도 섞이지 않는다). 모두 없으면 아무 목록이나.
    /// 같은 조건이면 그 뒤 첫 목록, 없으면 바로 앞 목록
    pub(super) fn find(&self, at: usize, n: usize) -> Option<(usize, &str)> {
        self.lists_for(at).into_iter().find_map(|(_, l)| {
            let (_, items) = self.lists.iter().find(|x| x.0 == l)?;
            let (_, text) = items.iter().find(|(k, _)| *k == n)?;
            Some((l, text.as_str()))
        })
    }

    /// [`Self::lists_for`]의 마지막 조건: 다른 글의 목록이다
    pub(super) const ANY: usize = 3;

    /// `at`번째 덩이의 번호를 찾아볼 목록: (맞은 조건, 덩이의 차례). 앞의 것이 먼저다
    pub(super) fn lists_for(&self, at: usize) -> Vec<(usize, usize)> {
        let mine = self.owner[at];
        let blocks = self.parts[at + 1..]
            .iter()
            .take_while(|(_, p)| matches!(p, Part::Block(_)))
            .count();
        let tier = |l: usize| {
            if mine.is_some() && self.owner[l] == mine {
                0
            } else if l == at + 1 + blocks {
                1
            } else if mine.is_none() && self.owner[l].is_none() {
                2
            } else {
                Self::ANY
            }
        };
        let mut out: Vec<(usize, usize)> = self.lists.iter().map(|(l, _)| (tier(*l), *l)).collect();
        out.sort_by_key(|&(t, l)| (t, l < at, l.abs_diff(at)));
        out
    }

    /// 손으로 쓴 글이 부른 번호를, 아직 본문에 있는 넣은 글의 출처로 이었는가. 앱은 어느 자료를 뜻했는지 모른다
    fn is_guess(&self, at: usize, list: usize) -> bool {
        let from = self.owner[list];
        from.is_some()
            && (self.owner[at] != from || self.mixed[at])
            && (0..self.parts.len()).any(|p| p != list && self.owner[p] == from)
    }

    pub(super) fn number(&mut self, text: &str) -> usize {
        let text = one_line(text);
        if let Some(i) = self.order.iter().position(|t| same_ref(t, &text)) {
            return i + 1;
        }
        self.order.push(text);
        self.order.len()
    }

    pub(super) fn line(&mut self, at: usize, line: &str) -> Vec<Inline> {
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
                Span::Link(t, u) => {
                    self.links += 1;
                    Inline::Link(t, u)
                }
                Span::Code(t) => {
                    self.codes += 1;
                    Inline::Code(t)
                }
                Span::Bold(on) => {
                    self.bolds += usize::from(on);
                    Inline::Bold(on)
                }
                Span::Cite(raw, ns) => {
                    let found: Option<Vec<(usize, String)>> = ns
                        .iter()
                        .map(|n| self.find(at, *n).map(|(l, t)| (l, t.to_string())))
                        .collect();
                    let Some(found) = found else {
                        return Inline::Text(raw);
                    };
                    if let Some((_, t)) = found.iter().find(|(l, _)| self.is_guess(at, *l)) {
                        let say = format!(
                            "{raw}을 추천 글의 출처({})로 이었습니다. 맞는지 보세요: {}",
                            short(t),
                            short(line)
                        );
                        if !self.guessed.contains(&say) {
                            self.guessed.push(say);
                        }
                    }
                    let mut new: Vec<usize> = Vec::new();
                    for (_, t) in &found {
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
pub(super) fn half_known(p: &Part, top: usize) -> bool {
    let lines = match p {
        Part::Heading(_, t) => std::slice::from_ref(t),
        Part::Para(l) | Part::List(l) | Part::Quote(l) => l,
        _ => return false,
    };
    lines.iter().flat_map(|l| doc::spans(l)).any(|s| {
        matches!(s, Span::Cite(_, ns) if ns.iter().any(|n| *n > top) && ns.iter().any(|n| *n <= top))
    })
}

/// 덩이마다 그 글을 넣은 요청(글자가 많은 쪽). 출처 목록을 함께 넣은 요청만 남긴다
fn owners(lines: &[(usize, Part)], made: &[(usize, i64, usize)]) -> Vec<Option<i64>> {
    let of = |i: usize| {
        let end = lines.get(i + 1).map_or(usize::MAX, |l| l.0);
        let mut chars: BTreeMap<i64, usize> = BTreeMap::new();
        for (line, make, n) in made {
            if (lines[i].0..end).contains(line) {
                *chars.entry(*make).or_default() += n;
            }
        }
        chars.into_iter().max_by_key(|c| c.1).map(|c| c.0)
    };
    let all: Vec<Option<i64>> = (0..lines.len()).map(of).collect();
    let is_list = |i: &usize| matches!(lines[*i].1, Part::Refs { .. });
    let listed: BTreeSet<i64> = (0..lines.len())
        .filter(is_list)
        .filter_map(|i| all[i])
        .collect();
    all.into_iter()
        .map(|o| o.filter(|m| listed.contains(m)))
        .collect()
}

/// 덩이마다 앱이 넣은 글과 그 밖의 글(또는 다른 요청의 글)이 섞였는가. 몇 글자 고친 것은 세지 않는다
fn mixed(text: &str, lines: &[(usize, Part)], made: &[(usize, i64, usize)]) -> Vec<bool> {
    let rows: Vec<usize> = text
        .lines()
        .map(|l| l.chars().filter(|c| !c.is_whitespace()).count())
        .collect();
    (0..lines.len())
        .map(|i| {
            let (a, b) = (lines[i].0, lines.get(i + 1).map_or(rows.len(), |l| l.0));
            let all: usize = rows[a.min(b)..b].iter().sum();
            let mut by: BTreeMap<i64, usize> = BTreeMap::new();
            for (_, make, n) in made.iter().filter(|m| (a..b).contains(&m.0)) {
                *by.entry(*make).or_default() += n;
            }
            by.into_values().max().is_some_and(|n| all > n + 8)
        })
        .collect()
}

/// `made`는 앱이 넣은 글이 있는 줄과 요청 번호([`yeobaek_core::provenance::Provenance::makes_by_line`])
pub(super) fn build(
    text: &str,
    blocks: &HashMap<i64, BlockIn>,
    made: &[(usize, i64, usize)],
    format: Format,
) -> Built {
    let lines = doc::parse_lines(text);
    let mut refs = Refs::new(text, &lines, made);
    // 목록에 없는 번호와 있는 번호를 함께 부른 곳(`[1, 9]`)이 있으면 번호를 바꾸지 않는다. 그곳의 1이 다른 자료를 가리키게 된다
    let total: usize = refs.lists.iter().map(|l| l.1.len()).sum();
    if let [(_, items)] = refs.lists[..]
        && lines.iter().any(|(_, p)| half_known(p, refs.top))
    {
        refs.order = items.iter().map(|(_, t)| one_line(t)).collect();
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
    let (mut codes, mut quoted) = (0, 0);
    let mut own_sources = false;
    for (at, (_, p)) in lines.iter().enumerate() {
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
            Part::Quote(lines) => {
                quoted += 1;
                let paras = lines.split(|l| l.is_empty()).filter(|p| !p.is_empty());
                let paras = paras.map(|p| p.iter().map(|l| refs.line(at, l)).collect());
                b.out.push(Out::Quote(paras.collect()));
            }
            Part::Code(lang, lines) => {
                codes += 1;
                b.out.push(Out::Code(lang.clone(), lines.join("\n")));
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
                let caption = one_line(&block.caption);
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
                        f.quote = data.quote.as_ref().map(|q| one_line(&q.text));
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
                        let title = one_line(&s.title);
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
    for (_, p) in &lines {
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
    count(
        &mut b.changes,
        codes,
        format!("```로 감싼 코드 {codes}개를 코드 상자로"),
    );
    count(
        &mut b.changes,
        quoted,
        format!("\"> \"로 적은 인용문 {quoted}개를 인용문으로"),
    );
    let (bolds, short_codes) = (refs.bolds, refs.codes);
    count(
        &mut b.changes,
        bolds,
        format!("\"**글**\"로 적은 {bolds}곳을 굵게"),
    );
    count(
        &mut b.changes,
        short_codes,
        format!("역따옴표(`)로 감싼 {short_codes}곳을 코드 글씨로"),
    );
    let links = refs.links;
    count(
        &mut b.changes,
        links,
        format!("\"[글](주소)\"로 적은 링크 {links}개를 글에 걸었습니다"),
    );
    if links > 0 && !format.is_blog() {
        b.before
            .push("링크의 주소는 눌러야 보입니다. 종이로 낼 글이면 주소를 글에 적으세요".into());
    }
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
    for (_, p) in &lines {
        if let Part::Refs { items, .. } = p {
            for (_, t) in items {
                if !refs.order.iter().any(|o| same_ref(o, &one_line(t))) {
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
    b.before.append(&mut refs.guessed);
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
