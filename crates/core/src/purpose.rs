//! 목적 파일. 빈칸 양식이고, 채운 칸만 쓴다. 비워둬도 시작된다.
//! 원문(`raw`)을 그대로 들고 다니며 요약하지 않는다. 매 호출에 원문으로 들어간다.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PurposeKind {
    /// 논문
    Paper,
    /// 글
    Essay,
}

/// 무엇을 쓰나: "논문", "블로그", "소설"이나 직접 적은 말. 자료 모으기가 이것을 보고 찾을 곳을 고른다.
/// 칸 모양([`PurposeKind`])과 따로 둔다(화면이 함께 정한다)
pub const GENRE: &str = "글 종류";
pub const COMMON_FIELDS: &[&str] = &[
    GENRE,
    "하고 싶은 말",
    "읽을 사람",
    "독자에게 바라는 것",
    "다루지 않을 내용",
    "분량과 마감",
    "아직 고민 중인 것",
];
pub const PAPER_FIELDS: &[&str] = &["연구 질문", "기여"];
pub const ESSAY_FIELDS: &[&str] = &["쓰게 된 계기", "남기고 싶은 느낌"];

/// 예전 칸 이름과 지금 이름. 예전에 쓴 목적 파일은 고치지 않고 지금 이름으로 읽는다(다음에 저장할 때 바뀐다)
const RENAMED: &[(&str, &str)] = &[
    ("누가 읽나", "읽을 사람"),
    ("읽고 나서 무엇을", "독자에게 바라는 것"),
    ("한 문장으로", "하고 싶은 말"),
    ("다루지 않을 것", "다루지 않을 내용"),
    ("분량·마감·제출처", "분량과 마감"),
    ("아직 확신 없는 것", "아직 고민 중인 것"),
    ("계기", "쓰게 된 계기"),
    ("독자가 느낄 것", "남기고 싶은 느낌"),
];

const HEAD: &str = "# 목적\n\n빈칸은 비워둬도 됩니다. 채운 칸만 씁니다.\n";

/// 빈 목적 파일
pub fn template(kind: PurposeKind) -> String {
    let extra = match kind {
        PurposeKind::Paper => PAPER_FIELDS,
        PurposeKind::Essay => ESSAY_FIELDS,
    };
    let mut out = String::from(HEAD);
    for f in COMMON_FIELDS.iter().chain(extra) {
        out.push_str("\n## ");
        out.push_str(f);
        out.push_str("\n\n");
    }
    out
}

/// 글에 든 칸으로 종류를 짐작한다. 논문 칸이 하나라도 있으면 논문, 아니면 글
pub fn kind_of(raw: &str) -> PurposeKind {
    let has = |f: &str| {
        raw.lines()
            .any(|l| l.strip_prefix("## ").map(str::trim) == Some(f))
    };
    if PAPER_FIELDS.iter().any(|f| has(f)) {
        PurposeKind::Paper
    } else {
        PurposeKind::Essay
    }
}

/// 종류에 맞는 칸 이름, 차례대로
pub fn field_names(kind: PurposeKind) -> Vec<&'static str> {
    let extra = match kind {
        PurposeKind::Paper => PAPER_FIELDS,
        PurposeKind::Essay => ESSAY_FIELDS,
    };
    COMMON_FIELDS.iter().chain(extra).copied().collect()
}

/// 첫 칸(`## `) 앞의 글. 사용자가 파일에 직접 적은 메모일 수 있다
fn preamble(raw: &str) -> &str {
    let mut end = 0;
    for line in raw.split_inclusive('\n') {
        if line.starts_with("## ") {
            break;
        }
        end += line.len();
    }
    raw[..end].trim_end()
}

/// 칸 값으로 목적 파일을 쓴다. 첫 칸 앞의 글은 `old`(지금 파일)의 것을 그대로 둔다. 양식에 없는 칸이라도 채워져 있으면 끝에 남긴다
/// (논문 ↔ 글로 바꿔도 쓴 내용을 잃지 않는다)
pub fn render(old: &str, kind: PurposeKind, values: &[(String, String)]) -> String {
    let names = field_names(kind);
    let value = |n: &str| {
        values
            .iter()
            .find(|(k, _)| k == n)
            .map(|(_, v)| v.trim())
            .unwrap_or("")
    };
    let mut out = match preamble(old) {
        head if head.trim().is_empty() => HEAD.to_string(),
        head => format!("{head}\n"),
    };
    let mut push = |name: &str, v: &str| {
        out.push_str("\n## ");
        out.push_str(name);
        out.push_str("\n\n");
        if !v.is_empty() {
            out.push_str(v);
            out.push_str("\n\n");
        }
    };
    for n in &names {
        push(n, value(n));
    }
    for (n, v) in values {
        if !names.contains(&n.as_str()) && !v.trim().is_empty() {
            push(n, v.trim());
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Purpose {
    /// 사용자가 쓴 그대로
    pub raw: String,
    /// 채운 칸만 (이름, 내용)
    pub fields: Vec<(String, String)>,
}

impl Purpose {
    pub fn parse(raw: &str) -> Self {
        let mut fields = Vec::new();
        let mut current: Option<(String, Vec<&str>)> = None;
        for line in raw.lines() {
            if let Some(name) = line.strip_prefix("## ") {
                if let Some((n, body)) = current.take() {
                    push_field(&mut fields, n, &body);
                }
                current = Some((name.trim().to_string(), Vec::new()));
            } else if let Some((_, body)) = current.as_mut() {
                body.push(line);
            }
        }
        if let Some((n, body)) = current.take() {
            push_field(&mut fields, n, &body);
        }
        Purpose {
            raw: raw.to_string(),
            fields,
        }
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.fields
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    pub fn is_blank(&self) -> bool {
        self.fields.is_empty()
    }

    /// 무엇을 쓰려는지 아직 모른다: 비었거나 글 종류만 골랐다
    pub fn has_no_topic(&self) -> bool {
        self.fields.iter().all(|(n, _)| n == GENRE)
    }
}

fn push_field(fields: &mut Vec<(String, String)>, name: String, body: &[&str]) {
    let text = body.join("\n").trim().to_string();
    if text.is_empty() {
        return;
    }
    let now = RENAMED.iter().find(|(old, _)| *old == name);
    let name = now.map_or(name, |(_, new)| new.to_string());
    // 예전 이름과 지금 이름의 칸이 함께 있으면 이어 붙인다(하나만 남기면 적은 것을 잃는다)
    match fields.iter_mut().find(|(n, _)| *n == name) {
        Some((_, have)) => {
            have.push('\n');
            have.push_str(&text);
        }
        None => fields.push((name, text)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_matches_template_when_blank() {
        for k in [PurposeKind::Paper, PurposeKind::Essay] {
            assert_eq!(render("", k, &[]), template(k));
            assert_eq!(render(&template(k), k, &[]), template(k));
        }
    }

    #[test]
    fn render_round_trips_and_keeps_fields_of_other_kind() {
        let values = vec![
            (
                "하고 싶은 말".to_string(),
                "긴 문맥의 앞부분 손실은 위치 인코딩 탓이다.".to_string(),
            ),
            ("연구 질문".to_string(), "왜 앞부분을 놓치나?".to_string()),
        ];
        let raw = render("", PurposeKind::Paper, &values);
        assert_eq!(kind_of(&raw), PurposeKind::Paper);
        assert_eq!(
            Purpose::parse(&raw).get("연구 질문"),
            Some("왜 앞부분을 놓치나?")
        );
        // 글로 바꿔도 연구 질문은 남는다
        let essay = render(&raw, PurposeKind::Essay, &values);
        assert_eq!(
            Purpose::parse(&essay).get("연구 질문"),
            Some("왜 앞부분을 놓치나?")
        );
        assert!(essay.contains("## 쓰게 된 계기"));
    }

    #[test]
    fn words_above_the_first_field_stay() {
        let values = vec![("하고 싶은 말".to_string(), "새 문장".to_string())];
        let kind = PurposeKind::Essay;
        let old =
            "# 목적\n\n마감 전에 선생님께 먼저 보인다.\n### 메모\n\n## 하고 싶은 말\n\n옛 문장\n";
        let new = render(old, kind, &values);
        assert!(
            new.starts_with("# 목적\n\n마감 전에 선생님께 먼저 보인다.\n### 메모\n\n## 글 종류\n")
        );
        assert!(new.contains("새 문장") && !new.contains("옛 문장"));
        assert_eq!(render(&new, kind, &values), new, "다시 저장해도 그대로");
        // 칸 없이 글만 적은 파일
        let plain = render("그냥 적은 글", kind, &values);
        assert!(plain.starts_with("그냥 적은 글\n\n## 글 종류\n"));
    }

    /// 칸 이름을 바꾸기 전에 쓴 파일: 지금 이름으로 읽히고, 저장하면 적은 것을 잃지 않고 옮겨진다
    #[test]
    fn files_with_the_old_names_still_read() {
        let old = "# 목적\n\n## 누가 읽나\n\n심사위원\n\n## 한 문장으로\n\n앞\n\n## 하고 싶은 말\n\n뒤\n\n## 내 칸\n\n메모\n";
        let p = Purpose::parse(old);
        assert_eq!(p.raw, old);
        assert_eq!(p.get("읽을 사람"), Some("심사위원"));
        assert_eq!(p.get("하고 싶은 말"), Some("앞\n뒤"));
        let new = render(old, PurposeKind::Essay, &p.fields);
        assert!(!new.contains("누가 읽나") && !new.contains("한 문장으로"));
        assert_eq!(Purpose::parse(&new).get("읽을 사람"), Some("심사위원"));
        assert_eq!(Purpose::parse(&new).get("내 칸"), Some("메모"));
    }

    #[test]
    fn blank_template_parses_as_blank() {
        let p = Purpose::parse(&template(PurposeKind::Paper));
        assert!(p.is_blank() && p.has_no_topic());
        let genre = |more: &str| Purpose::parse(&format!("## 글 종류\n\n소설\n{more}"));
        assert!(!genre("").is_blank() && genre("").has_no_topic());
        assert!(!genre("## 쓰게 된 계기\n\n지난여름\n").has_no_topic());
        assert!(p.raw.contains("## 연구 질문"));
    }

    #[test]
    fn filled_fields_are_read_and_raw_is_untouched() {
        let raw = template(PurposeKind::Essay).replace(
            "## 하고 싶은 말\n\n",
            "## 하고 싶은 말\n\n글쓰기는 생각하는 일이다.\n  두 번째 줄\n",
        );
        let p = Purpose::parse(&raw);
        assert_eq!(
            p.get("하고 싶은 말"),
            Some("글쓰기는 생각하는 일이다.\n  두 번째 줄")
        );
        assert_eq!(p.get("쓰게 된 계기"), None);
        assert_eq!(p.raw, raw);
    }
}
