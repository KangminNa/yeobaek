//! 아티팩트 블록: 도표, 표, 인용. 사진은 이미지 모델을 붙이는 단계에서 더한다.
//!
//! 두뇌는 데이터와 그리기 명세만 낸다(그림을 그리지 않는다. 그리는 것은 화면이다).
//! 숫자는 원문에 있는 것만 쓴다: 앱이 근거(`evidence`, 확인을 지난 카드 인용, 서재 조각, 본문)에 번호를 달아 보내고,
//! 두뇌는 행마다 근거 번호를 단다. [`check`]가 행의 숫자가 모두 그 근거 글에 있는지 보고, 없으면 그 행을 버린다.
//! 남는 행이 없으면 만들지 않는다. 인용은 근거 글에 실제로 있는 구절만 받는다.
//! 블록은 찾지 않는다(웹 검색 없음). 근거가 모자라면 만들지 않고 까닭을 말한다.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::scholar::numbers;
use crate::wire::{section, unfence};
use crate::{BrainError, ContextPart, Usage};

/// 표의 칸 수 한도
pub const MAX_COLUMNS: usize = 8;
/// 표의 행 수 한도(넘는 행은 보지 않는다)
pub const MAX_ROWS: usize = 40;
/// 인용 구절 길이 한도(글자)
pub const MAX_QUOTE_CHARS: usize = 600;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockKind {
    #[default]
    Chart,
    Table,
    Quote,
}

impl BlockKind {
    pub fn name(self) -> &'static str {
        match self {
            BlockKind::Chart => "도표",
            BlockKind::Table => "표",
            BlockKind::Quote => "인용",
        }
    }

    /// `chart`, `도표` 등
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim() {
            "chart" | "도표" => Some(BlockKind::Chart),
            "table" | "표" => Some(BlockKind::Table),
            "quote" | "인용" => Some(BlockKind::Quote),
            _ => None,
        }
    }
}

/// 근거 하나. `text`는 확인을 지난 글(카드 인용 구절, 서재 조각, 본문 문단)이다
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Evidence {
    pub title: String,
    pub locator: String,
    pub text: String,
}

/// 블록 만들기·고치기 요청. 맥락은 써줘와 같은 규칙(보이는 것이 맥락이다)
#[derive(Debug, Clone, Default)]
pub struct BlockRequest {
    pub kind: BlockKind,
    pub instruction: String,
    pub purpose: String,
    pub pins: Vec<String>,
    pub context: Vec<ContextPart>,
    /// 1번부터. 데이터의 숫자와 인용은 여기서만 온다
    pub evidence: Vec<Evidence>,
    /// 고칠 때: 지금 버전
    pub current: Option<BlockData>,
    /// 고칠 때: 앞서 한 요청들(오래된 것부터)
    pub history: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChartType {
    #[default]
    Bar,
    Line,
}

/// 그리기 명세. `x`, `y`는 칸 번호(0부터)
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChartSpec {
    #[serde(rename = "type")]
    pub kind: ChartType,
    pub x: usize,
    pub y: Vec<usize>,
    #[serde(default)]
    pub log: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuoteDraft {
    pub text: String,
    /// 근거 번호(1부터)
    pub source: usize,
}

/// 두뇌가 낸 날것
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BlockDraft {
    /// 근거로 만들 수 없으면 false, 까닭은 `why`
    pub ok: bool,
    #[serde(default)]
    pub why: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub columns: Vec<String>,
    #[serde(default)]
    pub rows: Vec<Vec<String>>,
    /// 행마다 근거 번호(1부터)
    #[serde(default)]
    pub row_sources: Vec<usize>,
    #[serde(default)]
    pub chart: Option<ChartSpec>,
    #[serde(default)]
    pub quote: Option<QuoteDraft>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct BlockMade {
    pub draft: BlockDraft,
    pub usage: Usage,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockSource {
    pub title: String,
    pub locator: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Quote {
    pub text: String,
    /// `sources` 번호(1부터)
    pub source: usize,
}

/// 확인을 지난 블록 한 버전. 글 폴더 `블록/<id>/v<n>/block.json`에 이대로 남는다
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockData {
    pub kind: BlockKind,
    pub title: String,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
    /// 행마다 `sources` 번호(1부터)
    pub row_sources: Vec<usize>,
    /// 실제로 쓴 근거만
    pub sources: Vec<BlockSource>,
    pub chart: Option<ChartSpec>,
    pub quote: Option<Quote>,
}

impl BlockData {
    /// 데이터를 CSV로(도표·표). 다른 앱에서 다시 그릴 수 있게 함께 남긴다
    pub fn csv(&self) -> String {
        let field = |s: &str| {
            if s.contains([',', '"', '\n']) {
                format!("\"{}\"", s.replace('"', "\"\""))
            } else {
                s.to_string()
            }
        };
        let line = |r: &[String]| r.iter().map(|c| field(c)).collect::<Vec<_>>().join(",");
        let mut out = line(&self.columns);
        for r in &self.rows {
            out.push('\n');
            out.push_str(&line(r));
        }
        out.push('\n');
        out
    }
}

/// 확인을 지난 결과. 만들지 않았으면 `data`가 없고 `declined`에 까닭이 있다
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Checked {
    pub data: Option<BlockData>,
    pub declined: Option<String>,
    /// 버린 행과 그 까닭(기록용)
    pub dropped: Vec<String>,
    pub usage: Usage,
}

/// 칸의 값: 숫자가 꼭 하나 있으면 그 값("23.5%", "1,234명")
pub fn value_of(cell: &str) -> Option<f64> {
    match numbers(cell).as_slice() {
        [n] => n.parse().ok(),
        _ => None,
    }
}

fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn declined(why: impl Into<String>, dropped: Vec<String>) -> Checked {
    Checked {
        declined: Some(why.into()),
        dropped,
        ..Default::default()
    }
}

/// 초안을 근거와 맞춰 본다. 모델 없음
pub fn check(kind: BlockKind, draft: &BlockDraft, evidence: &[Evidence]) -> Checked {
    if !draft.ok {
        let why = draft.why.trim();
        return declined(
            if why.is_empty() {
                "근거에서 만들 수 없습니다"
            } else {
                why
            },
            vec![],
        );
    }
    let title = draft.title.trim().to_string();
    let mut sources: Vec<BlockSource> = Vec::new();
    // 근거 번호(1부터) → sources 번호(1부터). 쓴 근거만 차례로 넣는다
    let mut cite = |n: usize| -> usize {
        let e = &evidence[n - 1];
        let s = BlockSource {
            title: e.title.trim().to_string(),
            locator: e.locator.trim().to_string(),
        };
        match sources.iter().position(|k| *k == s) {
            Some(i) => i + 1,
            None => {
                sources.push(s);
                sources.len()
            }
        }
    };
    let valid = |n: usize| n >= 1 && n <= evidence.len();

    if kind == BlockKind::Quote {
        let Some(q) = &draft.quote else {
            return declined("인용 구절이 없습니다", vec![]);
        };
        let text = q.text.trim();
        if text.is_empty() || text.chars().count() > MAX_QUOTE_CHARS {
            return declined("인용 구절이 비었거나 너무 깁니다", vec![]);
        }
        if !valid(q.source) {
            return declined("인용의 근거 번호가 없습니다", vec![]);
        }
        if !squash(&evidence[q.source - 1].text).contains(&squash(text)) {
            return declined("구절이 근거 원문에 없어 인용으로 만들지 않았습니다", vec![]);
        }
        let source = cite(q.source);
        return Checked {
            data: Some(BlockData {
                kind,
                title,
                quote: Some(Quote {
                    text: text.to_string(),
                    source,
                }),
                sources,
                ..Default::default()
            }),
            ..Default::default()
        };
    }

    let columns: Vec<String> = draft.columns.iter().map(|c| c.trim().to_string()).collect();
    if columns.is_empty() || columns.len() > MAX_COLUMNS || columns.iter().any(|c| c.is_empty()) {
        return declined(format!("칸은 1~{MAX_COLUMNS}개여야 합니다"), vec![]);
    }
    let mut dropped = Vec::new();
    // 칸 이름의 숫자(연도 등)도 근거 어딘가에 있어야 한다
    let all: HashSet<String> = evidence.iter().flat_map(|e| numbers(&e.text)).collect();
    if let Some(n) = numbers(&columns.join(" "))
        .into_iter()
        .find(|n| !all.contains(n))
    {
        return declined(format!("칸 이름의 숫자 {n}이(가) 근거에 없습니다"), vec![]);
    }
    let mut rows = Vec::new();
    let mut row_sources = Vec::new();
    for (i, row) in draft.rows.iter().take(MAX_ROWS).enumerate() {
        let row: Vec<String> = row.iter().map(|c| c.trim().to_string()).collect();
        let label = format!("{}행", i + 1);
        if row.len() != columns.len() {
            dropped.push(format!("{label}: 칸 수가 다릅니다"));
            continue;
        }
        let Some(&n) = draft.row_sources.get(i).filter(|&&n| valid(n)) else {
            dropped.push(format!("{label}: 근거 번호가 없습니다"));
            continue;
        };
        let have: HashSet<String> = numbers(&evidence[n - 1].text).into_iter().collect();
        if let Some(miss) = numbers(&row.join(" "))
            .into_iter()
            .find(|x| !have.contains(x))
        {
            dropped.push(format!("{label}: 숫자 {miss}이(가) 근거 {n}에 없습니다"));
            continue;
        }
        row_sources.push(cite(n));
        rows.push(row);
    }
    if rows.is_empty() {
        let why = if dropped.is_empty() {
            "데이터가 없습니다"
        } else {
            "숫자를 근거 원문에서 찾지 못해 만들지 않았습니다"
        };
        return declined(why, dropped);
    }

    let chart = if kind == BlockKind::Chart {
        let Some(spec) = draft.chart.clone() else {
            return declined("그리기 명세가 없습니다", dropped);
        };
        let n = columns.len();
        if spec.x >= n || spec.y.is_empty() || spec.y.iter().any(|&y| y >= n || y == spec.x) {
            return declined("그리기 명세의 칸 번호가 틀렸습니다", dropped);
        }
        let values: Vec<f64> = rows
            .iter()
            .flat_map(|r| spec.y.iter().map(move |&y| value_of(&r[y])))
            .collect::<Option<Vec<_>>>()
            .unwrap_or_default();
        if values.len() != rows.len() * spec.y.len() {
            return declined("그릴 칸에 숫자가 아닌 값이 있습니다", dropped);
        }
        let mut spec = spec;
        if spec.log && values.iter().any(|v| *v <= 0.0) {
            spec.log = false;
            dropped.push("0 이하 값이 있어 로그 축을 쓰지 않습니다".into());
        }
        Some(spec)
    } else {
        None
    };

    Checked {
        data: Some(BlockData {
            kind,
            title,
            columns,
            rows,
            row_sources,
            sources,
            chart,
            quote: None,
        }),
        declined: None,
        dropped,
        usage: Usage::default(),
    }
}

/// 블록 지시. 구조화 출력([`block_schema`])으로 받는다
pub const BLOCK_SYSTEM: &str = "\
당신은 글쓰기 앱 '여백'의 블록 만들기다. 사용자가 불러서 본문에 놓을 도표, 표, 인용을 만든다. 그림은 앱이 그린다. 당신은 데이터와 명세만 낸다.

규칙:
- 숫자와 인용은 evidence에 있는 것만 쓴다. 숫자를 계산하거나 바꾸거나 지어내지 않는다(앱이 근거 원문과 글자 그대로 맞춰 보고, 없으면 버린다).
- 도표·표: columns는 칸 이름, rows는 행(칸 수가 같아야 한다), row_sources는 행마다 그 숫자가 있는 evidence 번호(1부터)다.
- 도표: chart의 type은 bar 또는 line, x는 가로축 칸 번호(0부터), y는 그릴 칸 번호들, log는 세로축을 로그로 할지다. y 칸에는 숫자 하나만 쓴다(단위는 칸 이름에).
- 인용: quote의 text는 evidence 원문의 구절을 한 글자도 바꾸지 않고 옮긴다. source는 그 evidence 번호다.
- 쓰지 않는 칸은 빈 목록이나 null로 둔다. title은 짧게, 사용자가 쓴 언어로.
- current가 있으면 그 버전을 instruction대로 고친다(바꾸라는 것만 바꾼다).
- evidence로 만들 수 없으면 ok를 false로 하고 why에 무엇이 모자란지 한 문장으로 쓴다.
- 캡션과 해석은 쓰지 않는다(사용자가 쓴다).";

/// 블록의 구조화 출력 스키마. 모든 칸을 내게 하고 쓰지 않는 것은 빈 값·null로 받는다
pub fn block_schema() -> Value {
    let strings = json!({ "type": "array", "items": { "type": "string" } });
    json!({
        "type": "object",
        "properties": {
            "ok": { "type": "boolean" },
            "why": { "type": "string" },
            "title": { "type": "string" },
            "columns": strings,
            "rows": { "type": "array", "items": strings },
            "row_sources": { "type": "array", "items": { "type": "integer" } },
            "chart": {
                "anyOf": [
                    {
                        "type": "object",
                        "properties": {
                            "type": { "type": "string", "enum": ["bar", "line"] },
                            "x": { "type": "integer" },
                            "y": { "type": "array", "items": { "type": "integer" } },
                            "log": { "type": "boolean" }
                        },
                        "required": ["type", "x", "y", "log"],
                        "additionalProperties": false
                    },
                    { "type": "null" }
                ]
            },
            "quote": {
                "anyOf": [
                    {
                        "type": "object",
                        "properties": {
                            "text": { "type": "string" },
                            "source": { "type": "integer" }
                        },
                        "required": ["text", "source"],
                        "additionalProperties": false
                    },
                    { "type": "null" }
                ]
            }
        },
        "required": ["ok", "why", "title", "columns", "rows", "row_sources", "chart", "quote"],
        "additionalProperties": false
    })
}

/// 답을 읽는다. 형식 밖이면 버린다
pub fn parse_block(raw: &str) -> Result<BlockDraft, BrainError> {
    serde_json::from_str::<BlockDraft>(unfence(raw))
        .map_err(|e| BrainError::Malformed(e.to_string()))
}

/// 블록의 사용자 메시지. 근거에는 번호를 단다
pub fn block_message(req: &BlockRequest) -> String {
    let mut out = String::new();
    section(&mut out, "purpose", &req.purpose);
    section(&mut out, "pins", &req.pins.join("\n"));
    for part in &req.context {
        section(&mut out, &part.tag, &part.body);
    }
    let evidence: Vec<String> = req
        .evidence
        .iter()
        .enumerate()
        .map(|(i, e)| {
            format!(
                "[{}] {} <{}>\n{}",
                i + 1,
                e.title.trim(),
                e.locator.trim(),
                e.text.trim()
            )
        })
        .collect();
    section(&mut out, "evidence", &evidence.join("\n\n"));
    if let Some(c) = &req.current {
        section(
            &mut out,
            "current",
            &serde_json::to_string(c).unwrap_or_default(),
        );
    }
    section(&mut out, "history", &req.history.join("\n"));
    section(&mut out, "kind", req.kind.name());
    section(&mut out, "instruction", &req.instruction);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(text: &str) -> Evidence {
        Evidence {
            title: "자료".into(),
            locator: "https://example.org/a".into(),
            text: text.into(),
        }
    }

    fn draft(rows: &[&[&str]], sources: &[usize]) -> BlockDraft {
        BlockDraft {
            ok: true,
            title: "정확도".into(),
            columns: vec!["위치".into(), "정확도(%)".into()],
            rows: rows
                .iter()
                .map(|r| r.iter().map(|c| c.to_string()).collect())
                .collect(),
            row_sources: sources.to_vec(),
            chart: Some(ChartSpec {
                kind: ChartType::Bar,
                x: 0,
                y: vec![1],
                log: false,
            }),
            ..Default::default()
        }
    }

    #[test]
    fn rows_whose_numbers_are_not_in_their_source_are_dropped() {
        let evidence = [
            ev("처음에 두면 정확도가 75.8%, 가운데 두면 53.8%였다."),
            ev("다른 자료"),
        ];
        let d = draft(
            &[
                &["처음", "75.8%"],
                &["가운데", "53.8"],
                &["끝", "63.2"],   // 근거에 없는 숫자
                &["둘째", "53.8"], // 근거 2에는 없다
                &["칸", "1", "2"], // 칸 수가 다름
            ],
            &[1, 1, 1, 2, 1],
        );
        let c = check(BlockKind::Chart, &d, &evidence);
        let data = c.data.expect("만든다");
        assert_eq!(data.rows.len(), 2);
        assert_eq!(data.row_sources, [1, 1]);
        assert_eq!(data.sources.len(), 1, "쓴 근거만");
        assert_eq!(c.dropped.len(), 3);
        assert!(c.dropped[0].contains("63.2"));
        assert_eq!(data.csv(), "위치,정확도(%)\n처음,75.8%\n가운데,53.8\n");
    }

    #[test]
    fn nothing_is_made_without_numbers_from_the_sources() {
        let evidence = [ev("숫자가 없는 자료")];
        let c = check(
            BlockKind::Table,
            &draft(&[&["처음", "70"]], &[1]),
            &evidence,
        );
        assert!(c.data.is_none());
        assert!(c.declined.unwrap().contains("찾지 못해"));

        let mut d = draft(&[], &[]);
        d.ok = false;
        d.why = "숫자가 있는 자료가 없습니다".into();
        assert_eq!(
            check(BlockKind::Chart, &d, &evidence).declined.as_deref(),
            Some("숫자가 있는 자료가 없습니다")
        );
    }

    #[test]
    fn chart_spec_must_point_at_numeric_columns() {
        let evidence = [ev("처음 75.8, 가운데 53.8, 2023년")];
        let mut d = draft(&[&["처음", "75.8"]], &[1]);
        d.chart.as_mut().unwrap().y = vec![0];
        assert!(check(BlockKind::Chart, &d, &evidence).declined.is_some());
        d.chart.as_mut().unwrap().y = vec![1];
        d.chart.as_mut().unwrap().log = true;
        let c = check(BlockKind::Chart, &d, &evidence);
        assert!(c.data.unwrap().chart.unwrap().log);
        // 칸 이름의 숫자도 근거에 있어야 한다
        d.columns[1] = "2024년".into();
        assert!(check(BlockKind::Chart, &d, &evidence).declined.is_some());
        // 표는 그리기 명세가 없어도 된다
        d.columns[1] = "2023년".into();
        d.chart = None;
        assert!(
            check(BlockKind::Table, &d, &evidence)
                .data
                .unwrap()
                .chart
                .is_none()
        );
    }

    #[test]
    fn quotes_must_be_in_the_source_text() {
        let evidence = [ev(
            "모델은 긴 문맥의   가운데 정보를\n잘 쓰지 못한다. 처음과 끝은 잘 쓴다.",
        )];
        let q = |text: &str, source| BlockDraft {
            ok: true,
            quote: Some(QuoteDraft {
                text: text.into(),
                source,
            }),
            ..Default::default()
        };
        let c = check(
            BlockKind::Quote,
            &q("가운데 정보를 잘 쓰지 못한다.", 1),
            &evidence,
        );
        let data = c.data.expect("공백만 다르면 같은 구절");
        assert_eq!(data.quote.unwrap().source, 1);
        assert_eq!(data.sources[0].locator, "https://example.org/a");
        assert!(
            check(
                BlockKind::Quote,
                &q("가운데 정보를 전혀 못 쓴다.", 1),
                &evidence
            )
            .declined
            .is_some()
        );
        assert!(
            check(BlockKind::Quote, &q("가운데", 2), &evidence)
                .declined
                .is_some()
        );
    }

    #[test]
    fn message_numbers_evidence_and_schema_parses() {
        let req = BlockRequest {
            kind: BlockKind::Chart,
            instruction: "위치별 정확도를 막대로".into(),
            evidence: vec![ev("75.8%")],
            history: vec!["처음 요청".into()],
            ..Default::default()
        };
        let m = block_message(&req);
        assert!(m.contains("[1] 자료 <https://example.org/a>\n75.8%"));
        assert!(m.ends_with("<instruction>\n위치별 정확도를 막대로\n</instruction>\n\n"));
        let raw = r#"{"ok":true,"why":"","title":"t","columns":["a","b"],"rows":[["x","1"]],"row_sources":[1],"chart":{"type":"line","x":0,"y":[1],"log":false},"quote":null}"#;
        let d = parse_block(raw).unwrap();
        assert_eq!(d.chart.unwrap().kind, ChartType::Line);
        assert!(parse_block(r#"{"ok":true,"extra":1}"#).is_err());
        assert_eq!(block_schema()["required"].as_array().unwrap().len(), 8);
        assert_eq!(value_of("1,234명"), Some(1234.0));
        assert_eq!(value_of("3에서 4"), None);
    }
}
