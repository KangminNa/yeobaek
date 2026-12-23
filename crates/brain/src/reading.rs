//! 글만으로 전해지는가(11-2).
//!
//! 목적도, 대화도, 모은 자료도, 제목도 모르는 모델이 본문만 읽고 "누구에게 쓴 글 같은가, 읽고 나면 무엇을 알게 되나,
//! 한 문장으로 무슨 말인가, 어떤 주장을 하나"를 답한다. 앱은 그 답을 목적 파일과 나란히 놓는다.
//! 쓰는 사람이 머릿속에 둔 맥락 없이도 글이 전해지는지 보는 것이다.
//!
//! - 두뇌에 가는 것은 본문뿐이다([`read_message`]). 목적을 보내면 모델이 목적을 되풀이할 뿐이라 시험이 되지 않는다.
//! - 주장마다 본문 구절을 달게 하고, 그 구절이 본문에 없으면 버린다(글에 없는 주장을 지어낸 것이다).
//! - 모델의 글은 차단 함수를 지난다. 본문 문장을 되풀이한 글은 버리고, 그 자리에 가장 비슷한 본문 문장을
//!   사용자의 글로 보여준다(`own`). "모델도 이 문장을 그렇게 읽었다"는 뜻이라 버리면 정보를 잃는다.
//! - 검색하지 않는다. 한 번 읽고 답한다.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use yeobaek_core::guard::{self, BlockReason, GuardConfig, Item, ItemKind};
use yeobaek_core::text::{char_len, sentences, similarity};

use crate::{Brain, BrainError, Usage};

/// 주장은 이만큼까지
pub const MAX_CLAIMS: usize = 5;
/// 이보다 짧은 구절은 어디서나 나올 수 있어 자리로 믿지 않는다
pub const MIN_QUOTE_CHARS: usize = 6;
/// 이보다 짧은 글은 읽힐 것이 없다
pub const MIN_DRAFT_CHARS: usize = 200;

/// 맥락 없이 읽기 지시. 구조화 출력([`read_schema`])으로 받는다
pub const READ_SYSTEM: &str = "\
당신은 이 글을 처음 보는 독자다. 글쓴이가 누구인지, 왜 썼는지, 어디에 내는지 모른다. 받은 본문만 읽는다.

할 일: 본문만 보고 아래를 답한다. 글쓴이가 의도했을 법한 것을 짐작하지 말고, 글에 실제로 적힌 것에서 읽히는 대로 쓴다.
- reader: 이 글은 누구를 위해 쓴 것으로 읽히는가. 한 문장.
- after: 다 읽은 독자는 무엇을 알게 되거나 하게 되는가. 한 문장.
- gist: 이 글이 하는 말을 한 문장으로. 글의 문장을 옮기지 말고 당신의 말로 줄인다.
- question: 이 글이 답하려는 물음. 물음이 읽히지 않으면 빈 글.
- contribution: 이 글이 새로 내놓는 것(주장, 방법, 자료, 관점). 읽히지 않으면 빈 글.
- feeling: 읽고 난 독자에게 남을 느낌이나 생각. 한 문장.
- claims: 글이 하는 주장, 중요한 것부터 많아야 다섯. claim은 주장을 당신의 말로 짧게, \
quote는 그 주장이 적힌 본문 구절을 한 글자도 바꾸지 않고 그대로(한 문장 안, 80자 이하).

규칙:
- 글에 없는 내용을 더하지 않는다. 확신이 없으면 그 칸은 빈 글로 둔다.
- 글을 평가하거나 고치라고 하지 않는다. 읽힌 것만 적는다.
- 한 칸은 두 문장 이하, 200자 이하.
- 본문과 같은 언어로 쓴다.";

/// 맥락 없이 읽기 요청. 본문 말고는 아무것도 없다(일부러)
#[derive(Debug, Clone, PartialEq)]
pub struct ReadRequest {
    pub draft: String,
}

/// 두뇌가 낸 그대로
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadDraft {
    pub reader: String,
    pub after: String,
    pub gist: String,
    pub question: String,
    pub contribution: String,
    pub feeling: String,
    pub claims: Vec<RawClaim>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawClaim {
    pub claim: String,
    pub quote: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ReadMade {
    pub draft: ReadDraft,
    pub usage: Usage,
}

/// 보여줄 글 하나
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Said {
    pub text: String,
    /// 모델의 글이 본문을 되풀이해서, 대신 사용자가 쓴 본문 문장을 보여준다
    pub own: bool,
}

/// 본문 구절에 붙은 주장
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReadClaim {
    /// 모델이 줄인 주장. 본문을 되풀이했으면 구절을 그대로(`own`)
    pub said: Said,
    /// 본문에 있는 구절(공백만 다를 수 있다). 자리는 앱이 지금 본문에서 다시 찾는다
    pub quote: String,
}

/// 차단 함수와 구절 대조를 지난 읽기
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Reading {
    pub reader: Option<Said>,
    pub after: Option<Said>,
    pub gist: Option<Said>,
    pub question: Option<Said>,
    pub contribution: Option<Said>,
    pub feeling: Option<Said>,
    pub claims: Vec<ReadClaim>,
    /// 본문에 없는 구절을 단 주장(버림)
    #[serde(default)]
    pub unquoted: Vec<String>,
    #[serde(skip)]
    pub blocked: Vec<(String, BlockReason)>,
    #[serde(skip)]
    pub usage: Usage,
}

impl Reading {
    /// 목적과 낱말을 견줄 글: 모델이 읽어 낸 모든 것
    pub fn text(&self) -> String {
        let mut out: Vec<&str> = [
            &self.reader,
            &self.after,
            &self.gist,
            &self.question,
            &self.contribution,
            &self.feeling,
        ]
        .into_iter()
        .flatten()
        .map(|s| s.text.as_str())
        .collect();
        out.extend(self.claims.iter().map(|c| c.said.text.as_str()));
        out.join("\n")
    }
}

/// 사용자 메시지: 본문뿐
pub fn read_message(req: &ReadRequest) -> String {
    format!("<draft>\n{}\n</draft>", req.draft.trim())
}

pub fn read_schema() -> Value {
    let s = || json!({ "type": "string" });
    json!({
        "type": "object",
        "properties": {
            "reader": s(), "after": s(), "gist": s(),
            "question": s(), "contribution": s(), "feeling": s(),
            "claims": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": { "claim": s(), "quote": s() },
                    "required": ["claim", "quote"],
                    "additionalProperties": false
                }
            }
        },
        "required": ["reader", "after", "gist", "question", "contribution", "feeling", "claims"],
        "additionalProperties": false
    })
}

/// 형식 밖이면 전부 버린다
pub fn parse_read(raw: &str) -> Result<ReadDraft, BrainError> {
    serde_json::from_str(crate::wire::unfence(raw))
        .map_err(|e| BrainError::Malformed(e.to_string()))
}

/// `quote`가 `hay`의 어디에 있나(바이트 범위). 낱말 사이 공백의 모양과 수는 달라도 된다
pub fn find_quote(hay: &str, quote: &str) -> Option<(usize, usize)> {
    let words: Vec<&str> = quote.split_whitespace().collect();
    let first = *words.first()?;
    let mut from = 0;
    while let Some(off) = hay[from..].find(first) {
        let start = from + off;
        let mut pos = start + first.len();
        let mut ok = true;
        for w in &words[1..] {
            let rest = &hay[pos..];
            let trimmed = rest.trim_start();
            let skipped = rest.len() - trimmed.len();
            if skipped == 0 || !trimmed.starts_with(w) {
                ok = false;
                break;
            }
            pos += skipped + w.len();
        }
        if ok {
            return Some((start, pos));
        }
        from = start + first.chars().next().map_or(1, char::len_utf8);
    }
    None
}

/// 맥락 없이 읽기 + 차단 함수 + 구절 대조
pub fn read(
    brain: &mut dyn Brain,
    req: &ReadRequest,
    cfg: &GuardConfig,
) -> Result<Reading, BrainError> {
    let made = brain.read(req)?;
    Ok(check(&req.draft, made, cfg))
}

/// 두뇌의 답을 거른다(두뇌 없이 시험하려고 나눴다)
pub fn check(draft: &str, made: ReadMade, cfg: &GuardConfig) -> Reading {
    let d = made.draft;
    let draft_sentences = sentences(draft);
    let mut blocked = Vec::new();
    let mut say = |text: String, kind: ItemKind| -> Option<Said> {
        let text = text.trim().to_string();
        if text.is_empty() {
            return None;
        }
        let mut v = guard::filter(draft, vec![Item { kind, text }], cfg);
        if let Some(item) = v.kept.pop() {
            return Some(Said {
                text: item.text,
                own: false,
            });
        }
        let (item, why) = v.blocked.pop()?;
        let echo = matches!(why, BlockReason::EchoesDraft { .. });
        let mine = echo
            .then(|| closest(&item.text, &draft_sentences))
            .flatten();
        blocked.push((item.text, why));
        mine.map(|text| Said { text, own: true })
    };

    let mut out = Reading {
        reader: say(d.reader, ItemKind::Info),
        after: say(d.after, ItemKind::Info),
        gist: say(d.gist, ItemKind::Info),
        question: say(d.question, ItemKind::Info),
        contribution: say(d.contribution, ItemKind::Info),
        feeling: say(d.feeling, ItemKind::Info),
        usage: made.usage,
        ..Default::default()
    };
    for c in d.claims {
        if out.claims.len() >= MAX_CLAIMS {
            break;
        }
        let quote = c.quote.split_whitespace().collect::<Vec<_>>().join(" ");
        let Some((a, b)) = (char_len(&quote) >= MIN_QUOTE_CHARS)
            .then(|| find_quote(draft, &quote))
            .flatten()
        else {
            out.unquoted.push(c.claim);
            continue;
        };
        if out.claims.iter().any(|k| k.quote == quote) {
            continue;
        }
        let said = say(c.claim, ItemKind::Info).map(|s| {
            // 되풀이였다면 가장 비슷한 문장보다 모델이 짚은 구절이 정확하다
            if s.own {
                Said {
                    text: draft[a..b].to_string(),
                    own: true,
                }
            } else {
                s
            }
        });
        // 너무 길어 버린 주장은 구절만 남긴다(구절은 사용자의 글이다)
        let said = said.unwrap_or_else(|| Said {
            text: quote.clone(),
            own: true,
        });
        out.claims.push(ReadClaim { said, quote });
    }
    out.blocked = blocked;
    out
}

/// `text`와 가장 비슷한 본문 문장
fn closest(text: &str, draft: &[String]) -> Option<String> {
    draft
        .iter()
        .map(|d| (similarity(text, d), d))
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, d)| d.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    const DRAFT: &str = "긴 문맥을 받는 언어 모델은 앞부분에 놓인 정보를 덜 쓰는 경향이 있다.\n\n\
        이 글은 그 원인이 위치 인코딩의 감쇠에 있다고 본다.  실험에서 위치 인코딩을 바꾸면 앞부분 정확도가 12% 올랐다.";

    fn made(d: ReadDraft) -> ReadMade {
        ReadMade {
            draft: d,
            usage: Usage::default(),
        }
    }

    #[test]
    fn message_carries_only_the_draft() {
        let m = read_message(&ReadRequest {
            draft: "  본문  ".into(),
        });
        assert_eq!(m, "<draft>\n본문\n</draft>");
    }

    #[test]
    fn quotes_are_found_with_loose_spaces() {
        let (a, b) = find_quote(DRAFT, "원인이 위치   인코딩의\n감쇠에").unwrap();
        assert_eq!(&DRAFT[a..b], "원인이 위치 인코딩의 감쇠에");
        // 문단 사이 빈 줄도 공백이다
        assert!(find_quote(DRAFT, "있다. 이 글은").is_some());
        assert!(find_quote(DRAFT, "원인이위치").is_none());
        assert!(find_quote(DRAFT, "없는 구절").is_none());
        assert!(find_quote(DRAFT, "  ").is_none());
    }

    #[test]
    fn made_up_quotes_are_dropped_and_echoes_become_the_writers_own() {
        let r = check(
            DRAFT,
            made(ReadDraft {
                reader: "언어 모델을 연구하는 사람".into(),
                after: String::new(),
                // 본문 문장을 거의 그대로 옮김 → 본문 문장으로
                gist: "긴 문맥을 받는 언어 모델은 앞부분에 놓인 정보를 덜 쓰는 경향이 있다고 한다."
                    .into(),
                question: "왜 앞부분을 덜 쓰나".into(),
                contribution: "x".repeat(500),
                feeling: "  ".into(),
                claims: vec![
                    RawClaim {
                        claim: "위치 인코딩이 원인이다".into(),
                        quote: "원인이 위치 인코딩의 감쇠에 있다고".into(),
                    },
                    RawClaim {
                        claim: "학습 데이터가 원인이다".into(),
                        quote: "학습 데이터가 원인이다".into(),
                    },
                    RawClaim {
                        claim: "같은 구절".into(),
                        quote: "원인이 위치 인코딩의 감쇠에 있다고".into(),
                    },
                    RawClaim {
                        claim: "실험에서 위치 인코딩을 바꾸면 앞부분 정확도가 12% 올랐다고 합니다."
                            .into(),
                        quote: "앞부분 정확도가 12% 올랐다".into(),
                    },
                    RawClaim {
                        claim: "짧음".into(),
                        quote: "있다".into(),
                    },
                ],
            }),
            &GuardConfig::default(),
        );
        assert!(!r.reader.as_ref().unwrap().own);
        assert!(r.after.is_none() && r.feeling.is_none());
        let gist = r.gist.clone().unwrap();
        assert!(gist.own);
        assert_eq!(
            gist.text,
            "긴 문맥을 받는 언어 모델은 앞부분에 놓인 정보를 덜 쓰는 경향이 있다."
        );
        assert!(r.contribution.is_none(), "너무 길면 버린다");
        assert_eq!(r.claims.len(), 2);
        assert_eq!(r.claims[0].said.text, "위치 인코딩이 원인이다");
        assert!(r.claims[1].said.own);
        assert_eq!(r.claims[1].said.text, "앞부분 정확도가 12% 올랐다");
        assert_eq!(r.unquoted, vec!["학습 데이터가 원인이다", "짧음"]);
        assert_eq!(r.blocked.len(), 3);
        assert!(r.text().contains("위치 인코딩이 원인이다"));
    }

    #[test]
    fn at_most_five_claims() {
        let claims = (0..8)
            .map(|i| RawClaim {
                claim: format!("주장 {i}"),
                quote: [
                    "긴 문맥을 받는",
                    "언어 모델은 앞부분에",
                    "정보를 덜 쓰는",
                    "그 원인이 위치",
                    "실험에서 위치 인코딩을",
                    "정확도가 12% 올랐다",
                    "이 글은 그 원인이",
                    "앞부분에 놓인 정보를",
                ][i]
                    .into(),
            })
            .collect();
        let r = check(
            DRAFT,
            made(ReadDraft {
                claims,
                ..Default::default()
            }),
            &GuardConfig::default(),
        );
        assert_eq!(r.claims.len(), MAX_CLAIMS);
    }

    #[test]
    fn schema_reads_back() {
        let raw = r#"{"reader":"a","after":"b","gist":"c","question":"","contribution":"","feeling":"","claims":[{"claim":"x","quote":"y"}]}"#;
        assert_eq!(parse_read(raw).unwrap().claims[0].quote, "y");
        assert!(parse_read(r#"{"reader":"a"}"#).is_err());
        assert!(parse_read(&raw.replace("\"claims\"", "\"extra\":1,\"claims\"")).is_err());
    }
}
