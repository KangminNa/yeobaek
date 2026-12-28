//! 고칠 글과 앞 미리보기에 이미 있던 출처. 사용자가 적었거나 앞에서 확인한 것이라, 고치는 답에서도 그대로 둔다.

use std::collections::BTreeSet;

use yeobaek_core::doc::{self, Part};

use crate::{MakeRequest, SourceDraft, links, relabel, seen_key, unchecked_citations};

/// 출처 번호 하나를 답에서 어떻게 적을까([`relabel`])
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Cited {
    /// 적은 번호 그대로
    Keep,
    Number(usize),
    /// 번호 대신 문장 안에 적는 글
    Inline(String),
    /// 확인하지 못했다
    Lost,
}

#[derive(Default)]
pub(crate) struct Own {
    text: String,
    /// 코드인지 가릴 때 함께 볼 글: 위의 글과 쓰는 곳
    around: String,
    /// 적혀 있던 번호
    numbers: BTreeSet<usize>,
    /// 이어 고치면 앞 미리보기의, 아니면 고칠 글의 출처 목록. 1번부터 이어진다
    list: Vec<(usize, String)>,
}

/// 글의 마지막 출처 목록
fn last_list(text: &str) -> Vec<(usize, String)> {
    doc::parse(text)
        .into_iter()
        .rev()
        .find_map(|p| match p {
            Part::Refs { items, .. } => Some(items),
            _ => None,
        })
        .unwrap_or_default()
}

fn numbers(text: &str, around: &str) -> BTreeSet<usize> {
    let marks = doc::marks(text, around);
    marks.into_iter().flat_map(|m| m.numbers).collect()
}

impl Own {
    pub(crate) fn of(req: &MakeRequest) -> Self {
        let previous = req.previous.as_ref().map(|p| p.text.as_str());
        let target = req.target.as_deref();
        let text = [target, previous]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("\n\n");
        let near = req.context.iter().filter(|p| p.tag == "near");
        let around = near.fold(text.clone(), |all, p| all + "\n\n" + &p.body);
        Self {
            numbers: numbers(&text, &around),
            list: last_list(previous.or(target).unwrap_or_default()),
            text,
            around,
        }
    }

    /// 두뇌가 새 자료에 달 첫 번호: 이미 있던 가장 큰 번호의 다음. 연도(`[2023]`)는 번호로 보지 않는다
    pub(crate) fn first_new(&self) -> usize {
        let cited = self.numbers.iter().filter(|n| **n < 1000);
        cited.max().map_or(1, |n| n + 1)
    }

    /// 답의 번호와 출처 목록을 맞춘다. `map`은 두뇌가 댄 새 자료가 `sources`의 몇 번째인가(1부터, 버렸으면 `None`).
    ///
    /// - 있던 번호는 그대로 두고, 그 목록이 빠졌으면 되살린다. 새 자료는 그 목록에 이어 단다.
    /// - 있던 번호의 목록이 이 글 안에 없으면(본문 다른 곳에 있다) 새 자료는 번호 대신 `(제목, 주소)`로 적는다.
    ///   여기에 새 목록을 붙이면 있던 번호가 그 목록의 자료를 가리키게 된다
    pub(crate) fn settle(
        &self,
        text: &str,
        map: &[Option<usize>],
        sources: &[SourceDraft],
    ) -> String {
        let first = self.first_new();
        let fresh = |l: &str| doc::numbered(l).is_some_and(|(n, _)| n >= first);
        // 있던 목록에 두뇌가 새 줄을 이어 적었으면 뺀다. 확인한 것을 앱이 단다
        let mut lines: Vec<&str> = text
            .lines()
            .filter(|l| self.list.is_empty() || !fresh(l))
            .collect();
        let cites_own = !numbers(&lines.join("\n"), &self.around).is_disjoint(&self.numbers);
        let kept = if self.list.is_empty() {
            vec![]
        } else {
            last_list(&lines.join("\n"))
        };
        let (list, restore) = if !kept.is_empty() {
            (kept, false)
        } else if cites_own && !self.list.is_empty() {
            let old = |l: &str| doc::numbered(l).is_some_and(|i| self.list.contains(&i));
            lines.retain(|l| !old(l));
            (self.list.clone(), true)
        } else {
            (vec![], false)
        };
        let inline = list.is_empty() && cites_own;

        // 새 자료의 번호. 이미 목록에 있는 자료면 그 번호를 쓴다
        let mut added: Vec<String> = Vec::new();
        let places: Vec<Cited> = sources
            .iter()
            .map(|s| {
                let line = format!("{}, {}", s.title.trim(), s.url.trim());
                if inline {
                    return Cited::Inline(format!("({line})"));
                }
                let same = |t: &str| links(t).any(|u| seen_key(u) == seen_key(&s.url));
                if let Some((n, _)) = list.iter().find(|(_, t)| same(t)) {
                    return Cited::Number(*n);
                }
                let n = list.len() + added.len() + 1;
                added.push(format!("[{n}] {line}"));
                Cited::Number(n)
            })
            .collect();
        let label = |n: usize| {
            if self.numbers.contains(&n) {
                return Cited::Keep;
            }
            n.checked_sub(first)
                .and_then(|i| map.get(i).copied().flatten())
                .map_or(Cited::Lost, |i| places[i - 1].clone())
        };
        // 있던 주소와 확인한 주소 말고는 표시한다
        let pages: Vec<String> = links(&self.text)
            .chain(sources.iter().map(|s| s.url.as_str()))
            .map(seen_key)
            .collect();
        let body = relabel(lines.join("\n").trim(), &self.around, label);
        let mut out: Vec<String> = unchecked_citations(&body, &pages, &self.text)
            .lines()
            .map(String::from)
            .collect();
        // 두뇌가 남긴 목록의 마지막 줄 바로 뒤에 잇는다
        let end = |l: &String| doc::numbered(l).is_some_and(|(n, _)| n == list.len());
        if let (false, Some(at)) = (restore || list.is_empty(), out.iter().rposition(end)) {
            out.splice(at + 1..at + 1, added);
            return out.join("\n");
        }
        let mut tail: Vec<String> = Vec::new();
        if restore {
            tail.extend(list.iter().map(|(n, t)| format!("[{n}] {t}")));
        }
        tail.extend(added);
        let body = out.join("\n");
        match (body.is_empty(), tail.is_empty()) {
            (_, true) => body,
            (true, false) => tail.join("\n"),
            _ => format!("{body}\n\n{}", tail.join("\n")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::MockBrain;
    use crate::{Brain, BrainError, Made, Previous, SourceCheck, make};

    struct Pass;
    impl SourceCheck for Pass {
        fn check(&self, _: &str, _: &str) -> Result<(), String> {
            Ok(())
        }
    }

    /// 정해 둔 글과 자료를 내는 두뇌
    struct Says(&'static str, Vec<&'static str>);
    impl Brain for Says {
        fn name(&self) -> &str {
            "says"
        }
        fn model(&self) -> &str {
            "says"
        }
        fn collect(&mut self, p: &crate::CollectPacket) -> Result<crate::Collected, BrainError> {
            MockBrain::default().collect(p)
        }
        fn ask(&mut self, r: &crate::AskRequest) -> Result<crate::Reply, BrainError> {
            MockBrain::default().ask(r)
        }
        fn make(&mut self, _: &MakeRequest) -> Result<Made, BrainError> {
            Ok(Made {
                text: self.0.into(),
                sources: self
                    .1
                    .iter()
                    .map(|u| SourceDraft {
                        title: "새 자료".into(),
                        url: u.to_string(),
                        quote: "구절".into(),
                    })
                    .collect(),
                seen: self.1.iter().map(|u| u.to_string()).collect(),
                ..Default::default()
            })
        }
    }

    fn edit(target: &str, says: &'static str, urls: &[&'static str]) -> String {
        let req = MakeRequest {
            instruction: "맞춤법".into(),
            target: Some(target.into()),
            research: !urls.is_empty(),
            ..Default::default()
        };
        make(&mut Says(says, urls.to_vec()), &req, &Pass)
            .unwrap()
            .text
    }

    fn go_on(previous: &str, says: &'static str, urls: &[&'static str]) -> String {
        let req = MakeRequest {
            instruction: "더 짧게".into(),
            previous: Some(Previous {
                instruction: "근거".into(),
                text: previous.into(),
            }),
            research: !urls.is_empty(),
            ..Default::default()
        };
        make(&mut Says(says, urls.to_vec()), &req, &Pass)
            .unwrap()
            .text
    }

    /// 코드 속의 `arr[1]`은 출처 번호가 아니다: 바꾸지 않고, 새 자료의 번호도 밀지 않는다
    #[test]
    fn code_indexes_are_left_alone() {
        let target = "arr[0]과 arr[1]을 바꾼다.";
        assert_eq!(edit(target, "arr[1]을 바꾼다.", &[]), "arr[1]을 바꾼다.");
        assert_eq!(
            edit(target, "arr[1]을 바꾼다[1]. `b[2]`도.", &["https://a.kr/1"]),
            "arr[1]을 바꾼다[1]. `b[2]`도.\n\n[1] 새 자료, https://a.kr/1"
        );
        // 새로 쓸 때는 쓰는 곳의 글로 안다. 지어낸 출처는 그대로 표시한다
        let req = MakeRequest {
            instruction: "이어서".into(),
            context: vec![crate::ContextPart {
                tag: "near".into(),
                body: "arr[0]은 처음이다.".into(),
            }],
            ..Default::default()
        };
        let says = Says("arr[1]은 다음이다[1]. BERT[2]도 그렇다.", vec![]);
        let made = make(&mut { says }, &req, &Pass).unwrap();
        assert_eq!(
            made.text,
            "arr[1]은 다음이다[확인 필요]. BERT[확인 필요]도 그렇다."
        );
    }

    /// 모은 카드의 자료는 이번에 찾지 않았어도 댈 수 있다. 확인은 카드의 구절로 다시 한다
    #[test]
    fn cards_sent_along_can_be_cited() {
        struct Quote;
        impl crate::SourceCheck for Quote {
            fn check(&self, _: &str, quote: &str) -> Result<(), String> {
                (quote == "카드의 구절")
                    .then_some(())
                    .ok_or("없는 구절".into())
            }
        }
        struct Card(Vec<String>);
        impl Brain for Card {
            fn name(&self) -> &str {
                "card"
            }
            fn model(&self) -> &str {
                "card"
            }
            fn collect(
                &mut self,
                p: &crate::CollectPacket,
            ) -> Result<crate::Collected, BrainError> {
                MockBrain::default().collect(p)
            }
            fn ask(&mut self, r: &crate::AskRequest) -> Result<crate::Reply, BrainError> {
                MockBrain::default().ask(r)
            }
            fn make(&mut self, _: &MakeRequest) -> Result<Made, BrainError> {
                Ok(Made {
                    text: "숲은 시원하다[1]. 바다도 그렇다[2].".into(),
                    sources: ["https://a.kr/1", "https://b.kr/2"]
                        .map(|url| SourceDraft {
                            title: "두뇌가 적은 제목".into(),
                            url: url.into(),
                            quote: String::new(),
                        })
                        .to_vec(),
                    seen: self.0.clone(),
                    ..Default::default()
                })
            }
        }
        let req = MakeRequest {
            instruction: "근거".into(),
            research: true,
            known: vec![SourceDraft {
                title: "숲".into(),
                url: "https://a.kr/1".into(),
                quote: "카드의 구절".into(),
            }],
            ..Default::default()
        };
        // 이번 검색에 또 나왔는데 구절을 비워 둔 때도 카드의 것으로
        for seen in [vec![], vec!["https://a.kr/1".to_string()]] {
            let made = make(&mut Card(seen), &req, &Quote).unwrap();
            assert_eq!(
                made.text,
                "숲은 시원하다[1]. 바다도 그렇다[확인 필요].\n\n[1] 숲, https://a.kr/1"
            );
            assert_eq!(made.sources[0].quote, "카드의 구절");
        }
    }

    #[test]
    fn citations_already_in_the_text_survive_an_edit() {
        for same in [
            "나무 그늘은 길을 식힌다[1]. 또 그렇다[2, 3].",
            "방법은 https://blog.example/howto 에 있다. [지난 글](https://blog.example/old)도 보라.",
            "앞선 연구(김 외, 2020)가 있다. arr[0]과 arr[1], [2023]년.",
            "아직 모른다(김 외, 2020)[확인 필요].",
            "그늘은 시원하다[1].\n\n[1] 그늘 연구, https://a.example/1",
        ] {
            let says: &'static str = same;
            assert_eq!(edit(same, says, &[]), same);
        }
        // 묶음을 나눠 적어도 있던 번호다
        assert_eq!(edit("그렇다[1, 3].", "그렇다[1][3].", &[]), "그렇다[1][3].");
        // 두뇌가 새로 만든 것은 그대로 표시한다. 앞부분만 같은 주소도 새것이다
        assert_eq!(
            edit(
                "그렇다[1]. https://a.example/abc",
                "그렇다[1][4]. 아니다[4]. https://a.example/ab (박 외, 2021)",
                &[]
            ),
            "그렇다[1][확인 필요]. 아니다[확인 필요]. [확인 필요] (박 외, 2021)[확인 필요]"
        );
        assert_eq!(
            edit("가", "나(박 외, 2021)[4].", &[]),
            "나(박 외, 2021)[확인 필요]."
        );
        // 확인이 필요하다던 표시를 두뇌가 지워도 되살린다
        assert_eq!(
            edit(
                "모른다(김 외, 2020)[확인 필요].",
                "모른다(김 외, 2020).",
                &[]
            ),
            "모른다(김 외, 2020)[확인 필요]."
        );
    }

    #[test]
    fn going_on_brings_the_source_list_back() {
        let before = "그늘은 시원하다[1]. 싸다[2].\n\n[1] 가, https://a.example/1\n[2] 나, https://a.example/2";
        let list = "\n\n[1] 가, https://a.example/1\n[2] 나, https://a.example/2";
        assert_eq!(
            go_on(before, "시원하고[1] 싸다[2].", &[]),
            format!("시원하고[1] 싸다[2].{list}")
        );
        // 두뇌가 목록을 남겼으면 두 번 달지 않는다
        assert_eq!(go_on(before, before, &[]), before);
        // 일부만 남겼으면 목록을 통째로 하나로
        assert_eq!(
            go_on(before, "싸다[2].\n\n[2] 나, https://a.example/2", &[]),
            format!("싸다[2].{list}")
        );
        // 부르는 번호가 하나도 없으면 목록도 없다
        assert_eq!(go_on(before, "시원하고 싸다.", &[]), "시원하고 싸다.");
    }

    #[test]
    fn new_sources_never_take_a_number_already_used() {
        // 앞 미리보기에 이어 단다. 같은 자료를 다시 찾았으면 있던 번호를 쓴다
        let before = "시원하다[1].\n\n[1] 가, https://a.example/1";
        assert_eq!(
            go_on(
                before,
                "시원하다[1]. 싸다[2]. 다시[3].",
                &["https://b.example/2", "https://a.example/1/"]
            ),
            "시원하다[1]. 싸다[2]. 다시[1].\n\n[1] 가, https://a.example/1\n[2] 새 자료, https://b.example/2"
        );
        // 두뇌가 목록까지 적어도 하나다
        assert_eq!(
            go_on(
                before,
                "시원하다[1]. 싸다[2].\n\n[1] 가, https://a.example/1\n[2] 지어낸 제목, https://b.example/2",
                &["https://b.example/2"]
            ),
            "시원하다[1]. 싸다[2].\n\n[1] 가, https://a.example/1\n[2] 새 자료, https://b.example/2"
        );
        // 있던 번호를 다 지웠으면 1번부터
        assert_eq!(
            go_on(before, "싸다[2].", &["https://b.example/2"]),
            "싸다[1].\n\n[1] 새 자료, https://b.example/2"
        );
        // 고칠 글의 [1]은 본문 다른 곳의 목록을 가리킨다: 새 목록을 붙이지 않고 문장 안에 적는다
        assert_eq!(
            edit(
                "시원하다[1].",
                "시원하다[1]. 싸다[2].",
                &["https://b.example/2"]
            ),
            "시원하다[1]. 싸다(새 자료, https://b.example/2)."
        );
        // 있던 번호가 없으면 하던 대로
        assert_eq!(
            edit("시원하다.", "시원하다[1].", &["https://b.example/2"]),
            "시원하다[1].\n\n[1] 새 자료, https://b.example/2"
        );
    }

    #[test]
    fn the_brain_is_told_where_new_numbers_start() {
        let req = |target: &str, research| MakeRequest {
            instruction: "근거를 더해".into(),
            target: Some(target.into()),
            research,
            ..Default::default()
        };
        let told = |r: &MakeRequest| crate::wire::make_message(r).contains("<number_from>\n3\n");
        assert!(told(&req("가[1]. 나[2]. [2023]년", true)));
        assert!(!told(&req("가[1]. 나[2].", false)));
        assert!(!crate::wire::make_message(&req("가", true)).contains("number_from"));
    }
}
