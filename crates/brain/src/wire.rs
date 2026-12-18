//! 패널 답의 형식. 회사와 상관없이 같다.
//!
//! 두뇌는 `{"items": [{"kind": ..., "text": ...}]}` 하나만 낼 수 있다. 본문 문장은 이 형식에 자리가 없다.
//! 형식에 맞지 않는 답은 고쳐 쓰지 않고 통째로 버린다(기획서 미정 사항 "차단 함수의 빈틈").
//! 회사 연결(anthropic 등)은 이 모듈의 프롬프트와 스키마를 그대로 보내고, 받은 글을 [`parse_items`]에 넘긴다.

use serde::Deserialize;
use serde_json::{Value, json};
use yeobaek_core::guard::Item;

use crate::{AskRequest, BrainError, CollectPacket};

/// 모든 회사에 같은 지시를 보낸다. 바뀌지 않는 앞부분이라 프롬프트 캐시에 걸린다
pub const SYSTEM: &str = "\
당신은 글쓰기 앱 '여백'의 옆 패널이다. 사용자가 쓰는 글의 본문은 사용자가 100% 쓴다.

규칙:
- 본문에 넣을 문장, 문단, 고쳐 쓴 문장을 절대 쓰지 않는다. 초안 문장을 다시 말하거나 다듬어 주지도 않는다.
- 답은 항목 목록뿐이다. 항목 하나는 세 문장 이하, 300자 이하로 짧게 쓴다.
- 항목 종류: evidence(근거가 될 사실·자료), counter(반론), structure(구조에 대한 의견), \
gap(빠진 것, 받쳐야 할 주장), info(질문에 대한 정보), check(사용자가 확인할 것).
- 모르는 것은 지어내지 않는다. 출처를 댈 수 없으면 check 항목으로 확인하라고 쓴다.
- 사용자가 쓴 언어로 답한다.
- 목적과 고정한 결정은 사용자가 정한 기준이다. 거기에 맞춰 판단한다.";

/// 구조화 출력 스키마. 회사가 지원하면 이 스키마로 답을 강제한다
pub fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "items": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "kind": {
                            "type": "string",
                            "enum": ["evidence", "counter", "structure", "gap", "info", "check"]
                        },
                        "text": { "type": "string" }
                    },
                    "required": ["kind", "text"],
                    "additionalProperties": false
                }
            }
        },
        "required": ["items"],
        "additionalProperties": false
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Items {
    items: Vec<Item>,
}

/// 모델이 낸 글을 항목으로 읽는다. 형식 밖이면 전부 버린다
pub fn parse_items(raw: &str) -> Result<Vec<Item>, BrainError> {
    serde_json::from_str::<Items>(raw.trim())
        .map(|i| i.items)
        .map_err(|e| BrainError::Malformed(e.to_string()))
}

/// 그냥 물어보기의 사용자 메시지. 목적과 고정한 결정은 원문 그대로 넣는다
pub fn ask_message(req: &AskRequest) -> String {
    let mut out = String::new();
    section(&mut out, "purpose", &req.purpose);
    section(&mut out, "pins", &req.pins.join("\n"));
    section(&mut out, "draft", &req.draft);
    section(&mut out, "question", &req.question);
    out
}

/// 차면 보내기의 사용자 메시지
pub fn collect_message(p: &CollectPacket) -> String {
    let mut out = String::new();
    section(&mut out, "purpose", &p.purpose);
    section(&mut out, "pins", &p.pins.join("\n"));
    section(&mut out, "recent", &p.recent.join("\n\n"));
    section(&mut out, "focus", &p.focus.join("\n"));
    section(&mut out, "search_terms", &p.search_terms.join(", "));
    let task = if p.explore {
        "초점 밖을 본다: 이 글이 아직 다루지 않은 반론과 다른 관점을 찾아라."
    } else {
        "focus의 문장과 search_terms를 먼저 보고, 근거·반론·빈틈을 찾아라."
    };
    section(&mut out, "task", task);
    out
}

/// 빈 칸은 보내지 않는다
fn section(out: &mut String, tag: &str, body: &str) {
    let body = body.trim();
    if body.is_empty() {
        return;
    }
    out.push_str(&format!("<{tag}>\n{body}\n</{tag}>\n\n"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use yeobaek_core::guard::ItemKind;

    #[test]
    fn parses_items() {
        let items = parse_items(r#"{"items":[{"kind":"counter","text":"반론"}]}"#).unwrap();
        assert_eq!(items[0].kind, ItemKind::Counter);
    }

    #[test]
    fn prose_is_dropped() {
        let e = parse_items("좋은 질문이네요. 이렇게 써 보세요: ...").unwrap_err();
        assert!(matches!(e, BrainError::Malformed(_)));
    }

    #[test]
    fn unknown_kind_or_field_is_dropped() {
        assert!(parse_items(r#"{"items":[{"kind":"paragraph","text":"본문"}]}"#).is_err());
        assert!(parse_items(r#"{"items":[],"draft":"새 문단"}"#).is_err());
    }

    #[test]
    fn empty_sections_are_left_out() {
        let req = AskRequest {
            question: "이 주장 근거가 있나?".into(),
            ..Default::default()
        };
        let m = ask_message(&req);
        assert!(m.contains("<question>"));
        assert!(!m.contains("<draft>"));
    }
}
