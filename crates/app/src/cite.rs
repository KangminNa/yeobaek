//! 출처 달기: 커서가 있는 문장에 `[n]`을 달고 출처 목록에 `[n] 제목, 주소`를 더할 자리를 정한다.
//!
//! 한 글에 목록이 여럿일 수 있다(추천 글은 저마다 목록을 달고 들어온다). 어느 목록에 더해야 이 문장의 번호가 되는지는
//! 변환과 같은 규칙([`crate::convert::cites`])으로 고르고, 달고 난 글을 다시 읽어 새 번호는 이 자료를,
//! 전에 있던 번호는 모두 전과 같은 자료를 가리킬 때만 준다. 본문은 화면이 넣는다.

use serde::Serialize;
use yeobaek_core::doc;
use yeobaek_core::provenance::{Insert, Origin};
use yeobaek_core::text::one_line;

use crate::convert::cites::{self, Cite, Spot};
use crate::session::Session;
use crate::talk::byte_of_utf16;

/// 넣을 글 하나. 자리는 넣기 전 본문의 UTF-16
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Put {
    pub at: usize,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Cited {
    pub n: usize,
    /// 목록에 새로 더했나. 아니면 이미 있던 번호를 썼다
    pub listed: bool,
    /// 앞에서부터: 번호, (새 자료면) 목록의 줄
    pub puts: Vec<Put>,
}

/// 여백이 넣은 `[n]`과 목록의 줄은 글쓴이가 지은 글이 아니다(신호에서 뺀다). 그 꼴일 때만 믿는다
pub(crate) fn is_cite_insert(deleted: &str, inserted: &str) -> bool {
    let mark = |l: &str| {
        l.strip_prefix('[')
            .and_then(|l| l.strip_suffix(']'))
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    let listed = |l: &str| doc::numbered(l).is_some_and(|(_, t)| web(last_word(&t)));
    let mut lines = inserted.lines().filter(|l| !l.is_empty()).peekable();
    deleted.is_empty() && lines.peek().is_some() && lines.all(|l| mark(l) || listed(l))
}

pub(crate) fn web(address: &str) -> bool {
    address.starts_with("https://") || address.starts_with("http://")
}

fn last_word(s: &str) -> &str {
    s.split_whitespace().last().unwrap_or("")
}

/// 번호를 넣을 자리: 낱말 가운데면 그 낱말 뒤, 문장 끝의 마침표 뒤면 그 앞(`낮았다[1].`)
fn mark_at(text: &str, cursor: usize) -> usize {
    let mut at = cursor;
    // 이미 단 번호, 주소, `[글](주소)`의 안이면 그 뒤
    let line = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let mut end = line;
    for s in doc::spans(text[line..].lines().next().unwrap_or("")) {
        let start = end;
        end += s.size();
        if start < at && at < end && !matches!(s, doc::Span::Text(_)) {
            at = end;
            if !matches!(s, doc::Span::Cite(..)) {
                // 바로 붙은 조사("…를")까지
                let word = text[at..].find(|c: char| !c.is_alphanumeric());
                at += word.unwrap_or(text.len() - at);
            }
            break;
        }
    }
    let before = |at: usize| text[..at].chars().next_back();
    let after = |at: usize| text[at..].chars().next();
    // `2.3`의 점은 낱말의 일부다
    let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
    let inside = |at: usize| {
        let (b, a) = (before(at), after(at));
        let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
        let point = |c: Option<char>| matches!(c, Some('.' | ','));
        word(b) && word(a)
            || digit(b) && point(a) && digit(text[at + 1..].chars().next())
            || point(b) && digit(a) && digit(text[..at - 1].chars().next_back())
    };
    while inside(at) {
        at += after(at).map_or(1, char::len_utf8);
    }
    // 줄 끝의 빈칸은 건너뛴다
    let rest = text[at..].lines().next().unwrap_or("");
    if rest.trim().is_empty() {
        at = line.max(text[..at].trim_end_matches([' ', '\t']).len());
    }
    let end = text[..at]
        .trim_end_matches(['.', '!', '?', '…', '。'])
        .len();
    if end > line { end } else { at }
}

/// 그 자리 바로 앞에 잇달아 단 번호(`[1][2]`)
fn marks_before(text: &str, at: usize) -> Vec<usize> {
    let mut out = Vec::new();
    let mut rest = &text[..at];
    while let Some(inner) = rest.strip_suffix(']')
        && let Some(open) = inner.rfind('[')
        && let Some(ns) = doc::citation_numbers(&inner[open + 1..])
    {
        out.extend(ns);
        rest = &rest[..open];
    }
    out
}

impl Session {
    /// 카드의 `index`번째(0부터) 출처를 커서(UTF-16)가 있는 문장에 단다. 본문은 바꾸지 않고 넣을 것만 준다
    pub fn cite(&self, card: &str, index: usize, cursor: usize) -> Result<Cited, String> {
        const WHERE: &str = "출처를 달 문장에 커서를 두고 다시 눌러 주세요";
        if self.is_out_of_sync() {
            return Err("본문을 맞추는 중입니다. 잠시 뒤에 다시 눌러 주세요".into());
        }
        let source = self
            .all_cards()?
            .into_iter()
            .find(|c| c.id == card)
            .and_then(|c| c.sources.into_iter().nth(index))
            .ok_or("이 글에 없는 출처입니다")?;
        let url = source.locator.trim();
        if !web(url) {
            return Err("웹 주소가 있는 출처만 달 수 있습니다".into());
        }
        let entry = match one_line(&source.title).as_str() {
            "" => url.to_string(),
            t => format!("{t}, {url}"),
        };

        let text = self.tracker.doc();
        let at = mark_at(text, byte_of_utf16(text, cursor));
        let line = text[..at].matches('\n').count();
        let made = self.prov.makes_by_line(text);
        let old = cites::read(text, &made);
        let spots = old.spots(line).ok_or(WHERE)?;

        for spot in spots {
            let same = |t: &String| last_word(t).trim_end_matches('/') == url.trim_end_matches('/');
            let (n, listed) = match &spot {
                Spot::List { items, .. } => match items.iter().position(same) {
                    Some(i) => (i + 1, false),
                    None => (items.len() + 1, true),
                },
                Spot::End => (1, true),
            };
            let mark = format!("[{n}]");
            if marks_before(text, at).contains(&n) {
                if listed {
                    continue; // 목록에 없는 번호를 손으로 적어 두었다
                }
                return Err(format!(
                    "이 문장에는 이미 이 출처의 번호 {mark}가 달려 있습니다"
                ));
            }
            let mut puts = vec![(at, mark.clone())];
            if listed {
                puts.push(match &spot {
                    Spot::List { end, .. } => (*end, format!("\n{mark} {entry}")),
                    Spot::End => (text.trim_end().len(), format!("\n\n{mark} {entry}")),
                });
            }
            let want = match &spot {
                Spot::List { items, .. } if !listed => items[n - 1].clone(),
                _ => entry.clone(),
            };
            puts.sort_by_key(|p| p.0); // 목록이 문장보다 앞에 있을 수 있다. 같은 자리면 번호가 먼저다
            if self.keeps_meaning(&puts, &old.cites, &(mark, Some(vec![want]))) {
                let puts = puts
                    .into_iter()
                    .map(|(b, t)| Put {
                        at: text[..b].encode_utf16().count(),
                        text: t,
                    })
                    .collect();
                return Ok(Cited { n, listed, puts });
            }
        }
        Err(
            "본문에 이미 적힌 번호가 다른 자료를 가리키게 되어 달지 않았습니다. 출처 목록에 없는 번호가 있는지 봐 주세요"
                .into(),
        )
    }

    /// 넣고 나서 읽어도 새 번호는 이 자료를, 전에 있던 번호는 모두 전과 같은 자료를 가리키는가
    fn keeps_meaning(&self, puts: &[(usize, String)], old: &[Cite], new: &Cite) -> bool {
        let mut text = self.tracker.doc().to_string();
        let mut prov = self.prov.clone();
        for (b, t) in puts.iter().rev() {
            let at = text[..*b].encode_utf16().count();
            if prov
                .apply(at, "", t, Insert::As(Origin::AiWrite, None))
                .is_err()
            {
                return false;
            }
            text.insert_str(*b, t);
        }
        let mut got = cites::read(&text, &prov.makes_by_line(&text)).cites;
        let i = got.iter().zip(old).take_while(|(a, b)| a == b).count();
        i < got.len() && got.remove(i) == *new && got == old
    }
}

#[cfg(test)]
mod tests {
    use yeobaek_core::edit::{Edit, Via};
    use yeobaek_store::{CardRow, kind};

    use super::*;
    use crate::session::tests::{clock, session};

    fn with(doc: &str) -> Session {
        let s = session(doc);
        for (id, url) in [
            ("a", "https://a.kr/1"),
            ("b", "https://b.kr/2"),
            ("책", "자료/책.pdf"),
        ] {
            let sources = format!(r#"[{{"title":"자료 {id}","locator":"{url}","quote":"q"}}]"#);
            s.store()
                .add_card(&CardRow {
                    id: id.into(),
                    kind: "evidence".into(),
                    status: "new".into(),
                    sources,
                    trigger_reason: "{}".into(),
                    ..Default::default()
                })
                .unwrap();
        }
        s
    }

    fn edit(pos: usize, text: &str, via: Via) -> Edit {
        Edit {
            at_ms: 1,
            pos,
            deleted: String::new(),
            inserted: text.into(),
            via,
            make: None,
        }
    }

    /// `|`가 커서. 화면처럼 뒤의 것부터 넣는다. 넣은 뒤의 본문을 돌려준다
    fn put(s: &mut Session, card: &str, cursor: usize) -> Result<String, String> {
        let c = s.cite(card, 0, cursor)?;
        let edits: Vec<Edit> = c
            .puts
            .iter()
            .rev()
            .map(|p| edit(p.at, &p.text, Via::Cite))
            .collect();
        assert!(!s.record(&edits, None).unwrap().out_of_sync);
        Ok(s.tracker.doc().to_string())
    }

    fn cite(marked: &str, card: &str) -> Result<String, String> {
        let at = marked.find('|').unwrap();
        let mut s = with(&marked.replace('|', ""));
        put(&mut s, card, marked[..at].encode_utf16().count())
    }

    #[test]
    fn numbers_go_to_the_end_of_the_sentence_and_the_list_to_the_end_of_the_text() {
        let list = "\n\n[1] 자료 a, https://a.kr/1";
        for (from, to) in [
            ("숲은 시원하다.|", "숲은 시원하다[1]."),
            ("숲은 시원하다.  |", "숲은 시원하다[1].  "),
            ("숲은 시원|하다. 길은 덥다.", "숲은 시원하다[1]. 길은 덥다."),
            ("숲은 2|.3도 낮다.", "숲은 2.3도[1] 낮다."),
            ("“시원하다.”|", "“시원하다.”[1]"),
            (
                "[안|내](https://b.kr/x)를 보라",
                "[안내](https://b.kr/x)를[1] 보라",
            ),
            ("https://b.|kr/x 를 보라", "https://b.kr/x[1] 를 보라"),
            ("숲은| 시원하다", "숲은[1] 시원하다"),
            ("- 숲😀|", "- 숲😀[1]"),
        ] {
            let got = cite(from, "a").unwrap();
            let body = to.trim_end();
            assert_eq!(got, format!("{body}{list}{}", &to[body.len()..]), "{from}");
        }
    }

    #[test]
    fn a_list_is_continued_and_a_known_address_keeps_its_number() {
        let doc =
            "숲은 시원하다[1].\n\n길은 덥다.|\n\n참고문헌\n[1] 자료 a, https://a.kr/1/\n\n끝말.";
        assert_eq!(
            cite(doc, "b").unwrap(),
            "숲은 시원하다[1].\n\n길은 덥다[2].\n\n참고문헌\n[1] 자료 a, https://a.kr/1/\n[2] 자료 b, https://b.kr/2\n\n끝말."
        );
        assert_eq!(cite(doc, "a").unwrap(), doc.replace("다.|", "다[1]."));
        // 번호 뒤에 하나 더, 같은 것은 두 번 달지 않는다
        let one = "숲은 시원하다[1|].\n\n[1] 자료 a, https://a.kr/1";
        assert!(cite(one, "b").unwrap().starts_with("숲은 시원하다[1][2]."));
        assert!(cite(one, "a").unwrap_err().contains("번호 [1]가"));
        let two = "가[1][2].|\n\n[1] 자료 a, https://a.kr/1\n[2] 다, https://c.kr";
        assert!(cite(two, "a").unwrap_err().contains("이미"));
        // 목록이 문장보다 앞에 있어도
        let above = "가[1].\n\n[1] 자료 a, https://a.kr/1\n\n나|";
        assert_eq!(
            cite(above, "b").unwrap(),
            "가[1].\n\n[1] 자료 a, https://a.kr/1\n[2] 자료 b, https://b.kr/2\n\n나[2]"
        );
        // 손으로 적은 목록 없는 번호가 이 자료를 가리키게 되지 않는다
        assert!(cite("가[1]. 나.|", "a").unwrap_err().contains("이미 적힌"));
    }

    #[test]
    fn places_that_are_not_sentences_are_refused() {
        for doc in [
            "가\n|\n나",
            "가[1].\n\n[1] 자료 a, https://a.kr/1|",
            "가[1].\n\n참고문헌|\n[1] 자료 a, https://a.kr/1",
            "[[블록 1]]|",
            "```\n가|\n```",
            "|",
        ] {
            assert!(cite(doc, "b").unwrap_err().contains("커서를"), "{doc}");
        }
        assert!(cite("가.|", "책").unwrap_err().contains("웹 주소"));
        assert!(cite("가.|", "없음").is_err());
    }

    /// 추천 글이 달고 온 목록과 내 목록을 섞지 않는다
    #[test]
    fn lists_that_came_with_ai_text_are_left_to_that_text() {
        let mut s = with("내 문단이다.");
        s.previews
            .insert(7, "바람이 분다[1].\n\n[1] 바람, https://w.kr/9".into());
        let mut ai = edit(
            7,
            "\n\n바람이 분다[1].\n\n[1] 바람, https://w.kr/9",
            Via::AiWrite,
        );
        ai.make = Some(7);
        s.record(&[ai], None).unwrap();
        let ai = "바람이 분다[1].\n\n[1] 바람, https://w.kr/9";
        // 내 문장이면 내 목록을 새로, AI 문장이면 그 목록에
        let got = put(&mut s, "a", 7).unwrap();
        assert_eq!(
            got,
            format!("내 문단이다[1].\n\n{ai}\n\n[1] 자료 a, https://a.kr/1")
        );
        let at = got[..got.find("분다[1].").unwrap()].encode_utf16().count() + 6;
        let got = put(&mut s, "b", at).unwrap();
        assert!(
            got.contains(
                "분다[1][2].\n\n[1] 바람, https://w.kr/9\n[2] 자료 b, https://b.kr/2\n\n[1] 자료 a"
            ),
            "{got}"
        );
        // 다음에 단 내 문장은 내 목록을 잇는다
        assert!(
            put(&mut s, "b", 5)
                .unwrap()
                .ends_with("[1] 자료 a, https://a.kr/1\n[2] 자료 b, https://b.kr/2")
        );
    }

    /// 새 목록을 만들면 앞 문단의 [1]이 그것을 가리키게 되는 글: 있던 목록에 잇는다
    #[test]
    fn marks_already_there_keep_their_source() {
        let mut s = with("앞 문단.\n\n뒤 문단.");
        let text = "바람[1].\n\n[1] 바람, https://w.kr/9";
        s.previews.insert(7, text.into());
        let mut ai = edit(12, &format!("\n\n{text}"), Via::AiWrite);
        ai.make = Some(7);
        s.record(&[ai], None).unwrap();
        s.record(&[edit(4, "[1]", Via::Type)], None).unwrap(); // 손으로 AI 목록의 1을 부른다
        let c = s.cite("a", 0, 14).unwrap();
        assert_eq!((c.n, c.listed), (2, true));
        assert!(
            put(&mut s, "a", 14)
                .unwrap()
                .ends_with("https://w.kr/9\n[2] 자료 a, https://a.kr/1")
        );
    }

    #[test]
    fn what_the_app_puts_is_not_the_writers_words() {
        let mut s = with("숲은 시원하다.");
        let before = s.human_chars();
        put(&mut s, "a", 8).unwrap();
        assert!(!s.human_doc().contains("자료"), "{:?}", s.human_doc());
        assert!(s.human_chars() <= before + 1, "가린 자리의 빈칸 하나");
        assert_eq!(s.record(&[], Some(clock(9_000))).unwrap().signals, 0);
        // 그 꼴이 아니면 모르는 글로 둔다
        s.record(&[edit(0, "아무 글", Via::Cite)], None).unwrap();
        assert_eq!(s.store().event_count(kind::AI_UNVERIFIED).unwrap(), 1);
        for (text, ok) in [
            ("[12]", true),
            ("[1]\n\n[1] 가, https://a.kr", true),
            ("[1] 이 말은", false),
            ("[가]", false),
            ("", false),
        ] {
            assert_eq!(is_cite_insert("", text), ok, "{text}");
        }
    }
}
