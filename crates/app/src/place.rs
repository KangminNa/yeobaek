//! 본문 문단과 그 자리. 추천의 근거와 넣을 자리는 문단의 앞머리와 차례만 기록에 남는다. 볼 때마다 지금 본문에서 다시 찾는다.

use std::cmp::Reverse;

use yeobaek_brain::suggest::Material;
use yeobaek_core::text::{char_len, one_line};

use crate::block::marker_id;

/// 기록에 남길 때 이보다 짧게 자르지 않는다. 더 짧은 글의 말줄임표는 글쓴이가 쓴 것이다
pub(crate) const BRIEF_CHARS: usize = 80;
/// 이보다 짧은 글("나는", "결론")은 다른 문단의 첫머리이기도 하다
const SURE_CHARS: usize = 25;
/// 넣을 자리 앞 문단의 끝을 이만큼 보인다
const TAIL_CHARS: usize = 44;

/// 본문 문단 하나
pub(crate) struct Piece {
    /// 한 줄로 편 글
    pub line: String,
    /// 본문의 자리(UTF-16 [from, to))
    pub range: [usize; 2],
}

/// 본문 문단. 빈 줄 없이 줄만 바꿔 쓴 글이 `long`보다 길면 줄이 문단이다. 블록 자리와 앱이 단 출처 목록은 글이 아니다
pub(crate) fn pieces(doc: &str, long: usize) -> Vec<Piece> {
    let mut out = Vec::new();
    let mut lines: Vec<(usize, &str)> = Vec::new();
    let mut at = 0;
    for raw in doc.split('\n').chain([""]) {
        let line = raw.trim_end();
        if line.trim().is_empty() {
            flush(&mut lines, long, &mut out);
        } else if marker_id(line).is_none() {
            lines.push((at, line));
        }
        at += raw.encode_utf16().count() + 1;
    }
    out
}

/// 그 자리(UTF-16)의 문단이 몇째인가. 빈 줄이나 블록 자리면 바로 위, 위에 없으면 첫 문단
pub(crate) fn here(pieces: &[Piece], at: usize) -> usize {
    pieces.iter().rposition(|p| p.range[0] <= at).unwrap_or(0)
}

fn flush(lines: &mut Vec<(usize, &str)>, long: usize, out: &mut Vec<Piece>) {
    let lines = std::mem::take(lines);
    if lines.is_empty() || is_source_list(&lines) {
        return;
    }
    let chars: usize = lines.iter().map(|(_, l)| char_len(l) + 1).sum();
    let size = if chars > long + 1 { 1 } else { lines.len() };
    for part in lines.chunks(size) {
        let words: Vec<&str> = part.iter().map(|(_, l)| *l).collect();
        let (last, line) = part[part.len() - 1];
        out.push(Piece {
            line: one_line(&words.join(" ")),
            range: [part[0].0, last + line.encode_utf16().count()],
        });
    }
}

/// 앱이 추천 글 끝에 단 목록인가: `[1] 제목, https://…`이 1부터 이어진다
fn is_source_list(lines: &[(usize, &str)]) -> bool {
    lines.iter().enumerate().all(|(i, (_, l))| {
        l.strip_prefix(&format!("[{}] ", i + 1))
            .and_then(|l| l.rsplit_once(", http"))
            .is_some_and(|(_, address)| !address.contains(' '))
    })
}

/// 기록에 남은(짧게 자른) 글로 시작하는가. 뒤에 더 쓴 것은 같은 글이다
pub(crate) fn begins(now: &str, old: &str) -> bool {
    let cut = old.strip_suffix('…').filter(|h| char_len(h) >= BRIEF_CHARS);
    now.starts_with(cut.unwrap_or(old))
}

/// 기록에 남은 문단이 지금 몇째 문단인가. 여럿이면 그때의 차례에 가까운 것, 거리가 같으면 뒤의 것(앞에 문단이 끼어들어 밀린다).
/// 짧은 글(`***`, "응.")은 똑같아도 다른 문단일 수 있어 바로 앞 문단까지 같아야 한다.
/// 고쳐 써서 알아볼 수 없으면 없다. 짐작하지 않는다
pub(crate) fn find(pieces: &[Piece], old: &Material) -> Option<usize> {
    // 차례가 없는 것은 그것을 남기기 전의 기록이다
    let far = |i: usize| old.at.map_or(0, |at| at.abs_diff(i));
    let sure = char_len(&old.text) >= SURE_CHARS;
    let same = |i: &usize| {
        let line = &pieces[*i].line;
        match &old.prev {
            // 똑같은 짧은 줄이 여럿이던 글: 바로 앞 문단까지 같아야 한다
            Some(p) => {
                let before = i.checked_sub(1).map_or("", |j| &pieces[j].line);
                begins(line, &old.text) && begins(before, p) && p.is_empty() == before.is_empty()
            }
            None => *line == old.text || (sure || far(*i) <= 1) && begins(line, &old.text),
        }
    };
    (0..pieces.len())
        .filter(same)
        .min_by_key(|&i| (far(i), Reverse(i)))
}

/// 짧은 줄인데 똑같은 줄이 또 있는가("응.", `***`)
pub(crate) fn twin(pieces: &[Piece], i: usize) -> bool {
    let line = &pieces[i].line;
    char_len(line) < SURE_CHARS && pieces.iter().filter(|p| p.line == *line).count() > 1
}

/// 넣을 자리 앞 문단. 그 뒤로 나뉘었으면 그때의 끝이 있는 쪽이다
pub(crate) fn find_end(pieces: &[Piece], old: &Material) -> Option<usize> {
    let i = find(pieces, old)?;
    let Some(end) = old.end.as_deref().filter(|e| !pieces[i].line.contains(e)) else {
        return Some(i);
    };
    Some(
        (i + 1..pieces.len())
            .find(|&j| pieces[j].line.contains(end))
            .unwrap_or(i),
    )
}

/// 넣을 자리를 알아보게 보이는 앞 문단의 끝. 낱말 사이에서 자른다
pub(crate) fn tail(line: &str) -> String {
    let skip = char_len(line).saturating_sub(TAIL_CHARS);
    if skip == 0 {
        return line.to_string();
    }
    let end: String = line.chars().skip(skip).collect();
    let words = end.split_once(' ').map(|(_, rest)| rest);
    // 긴 낱말 하나뿐이면 그대로 자른다
    let words = words.filter(|w| char_len(w) > TAIL_CHARS / 2);
    format!("… {}", words.unwrap_or(&end))
}

#[cfg(test)]
mod tests {
    use yeobaek_brain::suggest::MaterialKind;

    use super::*;

    fn lines(doc: &str, long: usize) -> Vec<String> {
        let units: Vec<u16> = doc.encode_utf16().collect();
        let all = pieces(doc, long);
        for p in &all {
            let own = String::from_utf16(&units[p.range[0]..p.range[1]]).unwrap();
            let own: Vec<&str> = own.lines().filter(|l| marker_id(l).is_none()).collect();
            assert_eq!(one_line(&own.join(" ")), p.line, "자리의 글이 그 문단이다");
        }
        all.into_iter().map(|p| p.line).collect()
    }

    #[test]
    fn paragraphs_know_where_they_are() {
        let doc = "\n# 제목\n첫 줄 😀\r\n둘째 줄  \n\n[[블록 1]]\n\n셋째\n[[블록 2]]\n넷째\n\n[1] 숲, https://a.example/1\n[2] 길, https://a.example/2\n\n[1] 홍길동, 2020\n  \n끝";
        let whole = [
            "# 제목 첫 줄 😀 둘째 줄",
            "셋째 넷째",
            "[1] 홍길동, 2020",
            "끝",
        ];
        assert_eq!(lines(doc, 600), whole);
        // 길면 줄이 문단이다
        let split = lines(doc, 10);
        assert_eq!(split[..3], ["# 제목", "첫 줄 😀", "둘째 줄"]);
        assert_eq!(lines(&"가".repeat(700), 600).len(), 1);
        assert_eq!(lines("가\n나", 3).len(), 1);
        assert_eq!(lines("가\n나", 2).len(), 2);
        assert!(lines("", 600).is_empty() && lines("[[블록 1]]\n\n", 600).is_empty());
    }

    #[test]
    fn the_same_paragraph_is_found_by_its_words_and_order() {
        let long = "골목의 나무가 베인 뒤로 여름마다 더위가 달라졌다고 이웃들은 말한다. ".repeat(3);
        let long = long.trim();
        let cut = format!("{}…", long.chars().take(BRIEF_CHARS).collect::<String>());
        let old = |text: &str, at: Option<usize>| Material {
            kind: MaterialKind::Here,
            title: String::new(),
            text: text.into(),
            card: None,
            at,
            prev: None,
            end: None,
        };
        let doc = format!("나는 작년에 왔다.\n\n응.\n\n{long}\n\n나는 이제 안다\n\n응.\n\n……");
        let all = pieces(&doc, 600);
        let find = |text: &str, at| find(&all, &old(text, at));
        // 자른 글, 차례가 밀린 글
        assert_eq!(find(&cut, Some(2)), Some(2));
        assert_eq!(find(&cut, Some(9)), Some(2));
        // 같은 문단이 여럿이면 가까운 것
        assert_eq!(
            (find("응.", Some(1)), find("응.", Some(5))),
            (Some(1), Some(4))
        );
        // 짧은 글은 그 자리쯤에 있을 때만 이어 쓴 것이다
        assert_eq!(
            (find("나는", Some(3)), find("나는", Some(2))),
            (Some(3), Some(3))
        );
        assert_eq!(find("나는", Some(5)), None);
        assert_eq!(
            (find("……", Some(5)), find("없는 글", Some(1))),
            (Some(5), None)
        );
    }

    #[test]
    fn the_end_of_a_paragraph_is_cut_between_words() {
        assert_eq!(tail("짧은 문단이다."), "짧은 문단이다.");
        let long = format!(
            "{}서 있을 이유가 없는 길이 되었다.",
            "아주 긴 문단이다. ".repeat(20)
        );
        let end = tail(&long);
        assert!(end.starts_with("… ") && end.ends_with("서 있을 이유가 없는 길이 되었다."));
        assert!(char_len(&end) <= TAIL_CHARS + 2 && !end[4..].starts_with(' '));
        assert_eq!(char_len(&tail(&"가".repeat(90))), TAIL_CHARS + 2);
    }
}
