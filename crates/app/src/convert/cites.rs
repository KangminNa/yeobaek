//! 본문의 `[n]`이 저마다 어느 자료를 가리키나. 변환이 번호를 잇는 규칙([`super::read::Refs`]) 그대로 읽는다.

use yeobaek_core::doc::{self, Part, Span};

use super::read::Refs;

/// 적은 그대로와 가리키는 자료. 맞는 자료가 없으면 `None`
pub(crate) type Cite = (String, Option<Vec<String>>);

/// 새 출처를 둘 자리
pub(crate) enum Spot {
    /// 이미 있는 목록. `end`는 마지막 줄 끝(바이트)
    List { items: Vec<String>, end: usize },
    /// 글 끝에 새 목록
    End,
}

pub(crate) struct Read<'a> {
    text: &'a str,
    lines: Vec<(usize, Part)>,
    made: &'a [(usize, i64, usize)],
    /// 본문에 나온 차례대로
    pub cites: Vec<Cite>,
}

/// `made`는 앱이 넣은 글이 있는 줄과 요청 번호
pub(crate) fn read<'a>(text: &'a str, made: &'a [(usize, i64, usize)]) -> Read<'a> {
    let lines = doc::parse_lines(text);
    let refs = Refs::new(text, &lines, made);
    let mut cites = Vec::new();
    for (at, (_, p)) in lines.iter().enumerate() {
        let rows = match p {
            Part::Heading(_, t) => std::slice::from_ref(t),
            Part::Para(l) | Part::List(l) | Part::Quote(l) => l,
            _ => continue,
        };
        for s in rows.iter().flat_map(|l| doc::spans(l)) {
            if let Span::Cite(raw, ns) = s {
                let found = ns.iter().map(|n| Some(refs.find(at, *n)?.1.to_string()));
                cites.push((raw, found.collect()));
            }
        }
    }
    Read {
        text,
        lines,
        made,
        cites,
    }
}

impl Read<'_> {
    /// 이 줄의 문장에 새 출처를 단다면 둘 자리, 알맞은 것부터. 글이 아닌 줄(빈 줄, 블록, 코드, 목록)이면 없다
    pub(crate) fn spots(&self, line: usize) -> Option<Vec<Spot>> {
        let row = self.text.lines().nth(line)?;
        if row.trim().is_empty() || doc::is_refs_title(row) {
            return None;
        }
        let at = self.lines.iter().rposition(|(start, _)| *start <= line)?;
        if matches!(
            self.lines[at].1,
            Part::Refs { .. } | Part::Block(_) | Part::Code(..)
        ) {
            return None;
        }
        let refs = Refs::new(self.text, &self.lines, self.made);
        let (near, far): (Vec<_>, Vec<_>) = refs
            .lists_for(at)
            .into_iter()
            .partition(|(tier, _)| *tier < Refs::ANY);
        let list = |(_, i): (usize, usize)| self.list(i);
        // 다른 글의 목록에 얹기 전에 내 목록을 만들어 본다
        let near = near.into_iter().filter_map(list);
        let far = far.into_iter().filter_map(list);
        Some(near.chain([Spot::End]).chain(far).collect())
    }

    fn list(&self, i: usize) -> Option<Spot> {
        let (start, Part::Refs { items, .. }) = &self.lines[i] else {
            return None;
        };
        let last = items.len();
        let mut end = 0;
        for (n, row) in self.text.split('\n').enumerate() {
            end += row.trim_end().len();
            if n >= *start && doc::numbered(row).is_some_and(|(k, _)| k == last) {
                let items = items.iter().map(|(_, t)| t.clone()).collect();
                return Some(Spot::List { items, end });
            }
            end += row.len() - row.trim_end().len() + 1;
        }
        None
    }
}
