//! 패널 맨 위 "지금". 모델 없이 이 컴퓨터에서 계산한다(비용 0).
//!
//! - 초점 낱말: 최근 문단에서 많이 나온 키워드
//! - 고민한 곳: 최근 썼다 지운 표현과 그 자리의 문장
//! - 목적과 비교: 목적의 낱말 중 글 전체에 나온 것과 아직 안 나온 것.
//!   "다루지 않을 내용"의 낱말은 최근 문단에 나왔을 때만 알린다(이미 지나온 글을 계속 알리지 않는다)
//! - 오늘 쓴 양: 오늘 친 글자 수(붙여넣기 제외)와 본문 글자 수
//! - 자료 찾기까지: 쌓인 무게와 기준, 기다리는 조건
//!
//! 숫자 하나로 줄이지 않는다. "거리 0.37" 같은 값은 쓰는 사람이 무엇을 할지 알려주지 않는다.

use std::collections::HashSet;

use serde::Serialize;

use crate::edit::Hesitation;
use crate::keyword;
use crate::purpose::Purpose;
use crate::text::{char_len, paragraphs};
use crate::trigger::{Decision, Gate};

/// 초점 낱말은 마지막 몇 문단에서 본다
pub const FOCUS_PARAGRAPHS: usize = 2;
pub const FOCUS_WORDS: usize = 5;
/// "다루지 않을 내용"은 마지막 몇 문단에서 본다
pub const AVOID_PARAGRAPHS: usize = 3;

/// 목적에서 "무엇을 쓰나"를 말하는 칸. 분량·마감은 낱말 비교에 쓰지 않는다
const PURPOSE_TOPIC_FIELDS: &[&str] = &[
    "하고 싶은 말",
    "독자에게 바라는 것",
    "연구 질문",
    "기여",
    "쓰게 된 계기",
    "남기고 싶은 느낌",
];
const PURPOSE_AVOID_FIELD: &str = "다루지 않을 내용";

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Now {
    pub focus: Vec<String>,
    /// 최근 것부터
    pub hesitations: Vec<Hesitation>,
    pub purpose: PurposeFit,
    pub today: Today,
    pub next: Next,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct PurposeFit {
    /// 목적에 낱말을 비교할 칸이 채워져 있나
    pub has_topic: bool,
    /// 목적 낱말 중 글에 나온 것
    pub covered: Vec<String>,
    /// 아직 안 나온 것
    pub missing: Vec<String>,
    /// "다루지 않을 내용"에 적었는데 나온 낱말("지금"에서는 최근 문단만)
    pub avoided: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct Today {
    /// 오늘 친 글자 수(붙여넣기·되돌리기 제외)
    pub typed: usize,
    /// 지금 본문 글자 수
    pub doc_chars: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Next {
    pub weight: f32,
    pub threshold: f32,
    pub waiting_on: Vec<Gate>,
    /// 조건과 상관없이 쉬는 까닭(도는 중, 하루 한도, 멈춤). 두뇌 쪽을 아는 앱이 채운다
    pub hold: Option<String>,
}

pub struct Input<'a> {
    pub doc: &'a str,
    /// 사람이 쓴 글만 남긴 본문(`provenance::Provenance::mask`). 초점 낱말은 여기서 뽑는다.
    /// AI가 쓴 문단의 낱말이 초점이 되면 자료 수집이 AI 글을 따라간다
    pub human: &'a str,
    pub purpose: &'a Purpose,
    pub hesitations: &'a [Hesitation],
    pub typed_today: usize,
    pub decision: &'a Decision,
    pub threshold: f32,
}

pub fn compute(i: &Input) -> Now {
    let recent = last_paragraphs(i.doc, AVOID_PARAGRAPHS);
    Now {
        focus: keyword::top(&last_paragraphs(i.human, FOCUS_PARAGRAPHS), FOCUS_WORDS),
        hesitations: i.hesitations.iter().rev().cloned().collect(),
        purpose: PurposeFit {
            avoided: purpose_fit(i.purpose, &recent).avoided,
            ..purpose_fit(i.purpose, i.doc)
        },
        today: Today {
            typed: i.typed_today,
            doc_chars: char_len(i.doc),
        },
        next: Next {
            weight: i.decision.weight,
            threshold: i.threshold,
            waiting_on: i.decision.waiting_on.clone(),
            hold: None,
        },
    }
}

fn last_paragraphs(doc: &str, n: usize) -> String {
    let ps = paragraphs(doc);
    ps[ps.len().saturating_sub(n)..].join("\n\n")
}

/// 목적의 낱말이 `text`에 나왔나. "지금"과 추천은 글 전체에, 글만 읽기(11-2)는 모델이 읽어 낸 글에 쓴다
pub fn purpose_fit(p: &Purpose, text: &str) -> PurposeFit {
    let field_words = |names: &[&str]| -> Vec<String> {
        let mut seen = HashSet::new();
        names
            .iter()
            .filter_map(|n| p.get(n))
            .flat_map(keyword::keywords)
            .filter(|k| seen.insert(k.clone()))
            .collect()
    };
    let here = Written::new(text);

    let topic = field_words(PURPOSE_TOPIC_FIELDS);
    let found = here.find(&topic);
    let (covered, missing) = topic.iter().cloned().partition(|k| found.contains(k));
    let avoid = field_words(&[PURPOSE_AVOID_FIELD]);
    let found = here.find(&avoid);
    let avoided = avoid
        .iter()
        .filter(|k| found.contains(k))
        .cloned()
        .collect();
    PurposeFit {
        has_topic: !topic.is_empty(),
        covered,
        missing,
        avoided,
    }
}

/// 글에 나온 낱말. 같은 낱말의 다른 꼴 둘을 같게 본다: "들"("사람들"과 "사람"), 띄어쓰기("재택 근무"와 "재택근무").
/// 낱말의 앞부분만 같은 것은 다른 낱말이다("도시"와 "도시락")
struct Written {
    words: HashSet<String>,
    /// 이웃한 두 낱말을 붙인 것
    joined: HashSet<String>,
}

impl Written {
    fn new(text: &str) -> Self {
        let words: Vec<String> = keyword::keywords(text)
            .iter()
            .map(|w| singular(w).to_string())
            .collect();
        Self {
            joined: words.windows(2).map(|w| w.concat()).collect(),
            words: words.into_iter().collect(),
        }
    }

    /// `keys`(목적에 적힌 차례) 가운데 글에 나온 것
    fn find<'a>(&self, keys: &'a [String]) -> HashSet<&'a String> {
        let mut out: HashSet<&String> = keys
            .iter()
            .filter(|k| {
                let k = singular(k);
                self.words.contains(k) || self.joined.contains(k)
            })
            .collect();
        for pair in keys.windows(2) {
            let one = format!("{}{}", pair[0], singular(&pair[1]));
            if self.words.contains(&one) {
                out.extend(pair);
            }
        }
        out
    }
}

/// 끝의 "들"을 뗀다. 남는 것이 한 글자면 다른 낱말이다("아들")
fn singular(word: &str) -> &str {
    word.strip_suffix('들')
        .filter(|w| char_len(w) >= 2)
        .unwrap_or(word)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::purpose::{PurposeKind, render};
    use crate::trigger::{TriggerConfig, TriggerState, decide};

    fn purpose() -> Purpose {
        Purpose::parse(&render(
            "",
            PurposeKind::Paper,
            &[
                (
                    "하고 싶은 말".into(),
                    "긴 문맥에서 앞부분 손실은 위치 인코딩 때문이다".into(),
                ),
                ("다루지 않을 내용".into(), "학습 데이터".into()),
            ],
        ))
    }

    fn now(doc: &str, p: &Purpose) -> Now {
        let st = TriggerState {
            weight: 3.0,
            last_input_ms: Some(0),
            chars: 150,
            ..Default::default()
        };
        let d = decide(&TriggerConfig::default(), &st, 10_000);
        compute(&Input {
            doc,
            human: doc,
            purpose: p,
            hesitations: &[],
            typed_today: 120,
            decision: &d,
            threshold: 5.0,
        })
    }

    #[test]
    fn focus_comes_from_the_last_paragraphs() {
        let doc = "서론은 데이터셋 이야기.\n\n모델은 문맥을 본다.\n\n모델이 위치 인코딩을 쓴다. 인코딩 방식이 문제다.";
        let n = now(doc, &Purpose::parse(""));
        // 둘 다 두 번 나왔고, 같으면 나중에 나온 쪽(지금 쓰는 쪽)이 앞
        assert_eq!(n.focus[..2], ["인코딩", "모델"]);
        assert!(!n.focus.contains(&"데이터셋".to_string()), "오래된 문단");
    }

    #[test]
    fn purpose_fit_lists_covered_missing_and_avoided() {
        let doc = "긴 문맥에서 모델은 앞부분을 놓친다. 학습 데이터 탓일 수도 있다.";
        let n = now(doc, &purpose());
        assert!(n.purpose.has_topic);
        assert!(n.purpose.covered.contains(&"문맥".to_string()));
        assert!(n.purpose.missing.contains(&"인코딩".to_string()));
        assert_eq!(n.purpose.avoided, vec!["학습", "데이터"]);
    }

    #[test]
    fn covered_looks_at_the_whole_doc_but_avoided_only_at_recent_paragraphs() {
        let p = purpose();
        let first = "위치 인코딩이 문제다. 학습 데이터는 뺀다.";
        let doc = format!("{first}\n\n둘째 문단.\n\n셋째 문단.\n\n넷째 문단.");
        let n = now(&doc, &p);
        for w in ["위치", "인코딩"] {
            assert!(n.purpose.covered.contains(&w.to_string()), "{w}");
            assert!(!n.purpose.missing.contains(&w.to_string()), "{w}");
        }
        assert!(n.purpose.missing.contains(&"손실".to_string()));
        assert!(n.purpose.avoided.is_empty(), "지나온 문단");
    }

    #[test]
    fn plural_and_spacing_are_the_same_word() {
        let fit = |topic: &str, doc: &str| {
            let fields = [("하고 싶은 말".to_string(), topic.to_string())];
            purpose_fit(
                &Purpose::parse(&render("", PurposeKind::Essay, &fields)),
                doc,
            )
        };
        for (topic, doc) in [
            ("사람", "사람들이 걷는다."),
            ("사람들", "사람이 걷는다."),
            ("재택근무", "재택 근무를 한다."),
            ("재택 근무", "재택근무를 한다."),
        ] {
            let f = fit(topic, doc);
            assert!(f.has_topic && f.missing.is_empty(), "{topic}: {f:?}");
        }
        for (topic, doc) in [("도시", "도시락을 먹는다."), ("아들", "아이가 온다.")]
        {
            assert!(fit(topic, doc).covered.is_empty(), "{topic}");
        }
    }

    #[test]
    fn blank_purpose_has_no_topic() {
        let n = now("아무 글", &Purpose::parse(""));
        assert!(!n.purpose.has_topic);
        assert!(n.purpose.missing.is_empty());
    }

    #[test]
    fn today_and_next() {
        let n = now("다섯 글자다", &Purpose::parse(""));
        assert_eq!(n.today.typed, 120);
        assert_eq!(n.today.doc_chars, 6);
        assert_eq!(n.next.weight, 3.0);
        assert_eq!(n.next.waiting_on, vec![Gate::Weight]);
    }
}
