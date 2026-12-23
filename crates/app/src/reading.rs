//! 글만으로 전해지는가(11-2).
//!
//! 사용자가 "읽혀 보기"를 누르면 본문만(블록 자리 줄은 빼고) 대화 두뇌에 보낸다. 목적, 제목, 대화, 모은 자료는 가지 않는다.
//! 돌아온 읽기는 차단 함수와 구절 대조를 지난 것만 남기고(`yeobaek_brain::reading`), 목적 파일의 칸과 나란히 보여준다.
//!
//! - 부를 때만 돈다. 자동으로 돌지 않으므로 하루 한도에 걸지 않는다(대화와 같다).
//! - 요청은 `read`, 답은 `read_done` 이벤트에 남는다. 화면은 마지막 답을 보여준다. 그 뒤로 본문이 바뀌었으면 알린다.
//! - 주장의 자리는 볼 때마다 지금 본문에서 구절을 다시 찾는다(그사이 고쳐 썼으면 "찾지 못함").
//! - 목적과의 비교는 모델 없이 낱말로 한다(`now::purpose_fit`): 목적 낱말 중 읽힌 것과 안 읽힌 것,
//!   "다루지 않을 것"인데 읽힌 것.

use std::path::PathBuf;

use serde::Serialize;
use serde_json::json;
use yeobaek_brain::BrainError;
use yeobaek_brain::proxy::Routed;
use yeobaek_brain::reading::{MIN_DRAFT_CHARS, ReadRequest, Reading, Said, find_quote};
use yeobaek_core::now::{PurposeFit, purpose_fit};
use yeobaek_core::purpose::{self, PurposeKind};
use yeobaek_core::text::char_len;
use yeobaek_store::{UsageRow, kind};

use crate::block::without_markers;
use crate::session::Session;

/// 목적 칸 ↔ 읽기 칸
const COMMON_ROWS: &[(&str, Field)] = &[
    ("누가 읽나", Field::Reader),
    ("읽고 나서 무엇을", Field::After),
    ("한 문장으로", Field::Gist),
];
const PAPER_ROWS: &[(&str, Field)] = &[
    ("연구 질문", Field::Question),
    ("기여", Field::Contribution),
];
const ESSAY_ROWS: &[(&str, Field)] = &[("독자가 느낄 것", Field::Feeling)];

#[derive(Clone, Copy)]
enum Field {
    Reader,
    After,
    Gist,
    Question,
    Contribution,
    Feeling,
}

impl Field {
    fn of(self, r: &Reading) -> Option<Said> {
        match self {
            Field::Reader => r.reader.clone(),
            Field::After => r.after.clone(),
            Field::Gist => r.gist.clone(),
            Field::Question => r.question.clone(),
            Field::Contribution => r.contribution.clone(),
            Field::Feeling => r.feeling.clone(),
        }
    }
}

/// 글만 읽기 화면
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ReadingView {
    /// 마지막 읽기(없으면 아직 읽히지 않음)
    pub done: Option<ReadDone>,
    /// 목적 칸과 읽힌 것, 양식 차례대로
    pub rows: Vec<ReadRow>,
    pub claims: Vec<ReadClaimView>,
    /// 본문에 없는 구절을 달아 버린 주장 수
    pub unquoted: usize,
    /// 목적 낱말 중 읽힌 것과 안 읽힌 것
    pub fit: PurposeFit,
    /// 읽은 뒤로 본문이 바뀌었다
    pub stale: bool,
    /// 지금 본문 글자 수(블록 자리 줄 뺌)와 읽힐 수 있는 최소 글자 수
    pub chars: usize,
    pub min_chars: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ReadDone {
    pub at: u64,
    pub brain: String,
    pub model: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ReadRow {
    pub field: String,
    /// 목적에 적은 것(비었으면 없음)
    pub purpose: Option<String>,
    /// 글만 읽은 모델이 읽은 것
    pub read: Option<Said>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ReadClaimView {
    pub said: Said,
    pub quote: String,
    /// 지금 본문의 자리(UTF-16 [from, to)). 고쳐 써서 구절이 없어졌으면 없음
    pub range: Option<[usize; 2]>,
}

/// 두뇌로 갈 것과 돌아왔을 때 쓸 것
#[derive(Debug, Clone)]
pub struct PendingRead {
    pub path: PathBuf,
    /// read 이벤트 번호
    pub id: i64,
    pub hash: String,
    pub req: ReadRequest,
}

fn err(e: yeobaek_store::Error) -> String {
    format!("기록하지 못했습니다: {e}")
}

fn body_hash(body: &str) -> String {
    blake3::hash(body.trim().as_bytes()).to_hex().to_string()
}

impl Session {
    /// 읽힐 본문: 블록 자리 줄을 뺀 지금 본문 전체(사람이 쓴 글, 넣은 AI 글 모두. 독자가 보는 그대로)
    fn readable(&self) -> String {
        without_markers(self.tracker.doc())
    }

    /// 읽기를 시작한다: 요청을 기록하고 두뇌로 갈 것을 돌려준다
    pub fn begin_reading(&mut self, at_ms: u64) -> Result<PendingRead, String> {
        let body = self.readable();
        let chars = char_len(body.trim());
        if chars < MIN_DRAFT_CHARS {
            return Err(format!(
                "읽힐 글이 짧습니다. {MIN_DRAFT_CHARS}자 넘게 쓰면 읽힐 수 있습니다(지금 {chars}자)"
            ));
        }
        let hash = body_hash(&body);
        // 본문은 이미 편집 이벤트에 있다. 무엇을 보냈는지는 해시와 글자 수로 남긴다
        let id = self
            .store
            .append_event(
                at_ms,
                kind::READ,
                &json!({ "hash": hash, "chars": chars }).to_string(),
            )
            .map_err(err)?;
        Ok(PendingRead {
            path: self.path().to_path_buf(),
            id,
            hash,
            req: ReadRequest {
                draft: body.trim().to_string(),
            },
        })
    }

    /// 답을 기록한다. 실패도 남긴다(앱이 만든 오류 글. 회사의 오류 글은 이미 종류 이름만 남았다)
    pub fn finish_reading(
        &mut self,
        p: &PendingRead,
        result: &Result<Routed<Reading>, BrainError>,
        day: &str,
        at_ms: u64,
    ) -> Result<ReadingView, String> {
        let r = match result {
            Err(e) => {
                let data = json!({ "read": p.id, "why": e.to_string() });
                self.store
                    .append_event(at_ms, kind::READ_DONE, &data.to_string())
                    .map_err(err)?;
                return Err(e.to_string());
            }
            Ok(r) => r,
        };
        let u = &r.answer.usage;
        let row = UsageRow {
            input: u.input,
            output: u.output,
            cache_read: u.cache_read,
            searches: u.searches,
        };
        if let Err(e) = self.store.add_usage(day, &r.brain, &r.model, &row) {
            eprintln!("사용량을 기록하지 못했습니다: {e}");
        }
        let data = json!({
            "read": p.id,
            "hash": p.hash,
            "brain": r.brain,
            "model": r.model,
            "reading": r.answer,
            "blocked": r.answer.blocked.iter().map(|(t, why)| json!({ "text": t, "why": why })).collect::<Vec<_>>(),
        });
        self.store
            .append_event(at_ms, kind::READ_DONE, &data.to_string())
            .map_err(err)?;
        self.reading_view()
    }

    /// 마지막 읽기를 목적과 나란히
    pub fn reading_view(&self) -> Result<ReadingView, String> {
        let body = self.readable();
        let last = self
            .store
            .recent_events(&[kind::READ_DONE], 20)
            .map_err(err)?
            .into_iter()
            .rev() // 오래된 것부터 온다. 마지막 읽기를 보인다
            .filter_map(|e| {
                let v: serde_json::Value = serde_json::from_str(&e.data).ok()?;
                let reading: Reading = serde_json::from_value(v.get("reading")?.clone()).ok()?;
                let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
                Some((
                    ReadDone {
                        at: e.at,
                        brain: s("brain"),
                        model: s("model"),
                    },
                    s("hash"),
                    reading,
                ))
            })
            .next();

        let extra = match purpose::kind_of(&self.purpose.raw) {
            PurposeKind::Paper => PAPER_ROWS,
            PurposeKind::Essay => ESSAY_ROWS,
        };
        let filled = |name: &str| {
            self.purpose
                .get(name)
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_string)
        };
        let reading = last.as_ref().map(|(_, _, r)| r);
        let rows = COMMON_ROWS
            .iter()
            .chain(extra)
            .map(|(name, f)| ReadRow {
                field: name.to_string(),
                purpose: filled(name),
                read: reading.and_then(|r| f.of(r)),
            })
            .collect();

        let doc = self.tracker.doc();
        let claims = reading
            .map(|r| {
                r.claims
                    .iter()
                    .map(|c| ReadClaimView {
                        said: c.said.clone(),
                        quote: c.quote.clone(),
                        range: find_quote(doc, &c.quote).map(|(a, b)| {
                            let from = doc[..a].encode_utf16().count();
                            [from, from + doc[a..b].encode_utf16().count()]
                        }),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(ReadingView {
            stale: last
                .as_ref()
                .is_some_and(|(_, hash, _)| *hash != body_hash(&body)),
            fit: reading
                .map(|r| purpose_fit(&self.purpose, &r.text()))
                .unwrap_or_default(),
            unquoted: reading.map_or(0, |r| r.unquoted.len()),
            done: last.map(|(d, _, _)| d),
            rows,
            claims,
            chars: char_len(body.trim()),
            min_chars: MIN_DRAFT_CHARS,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use yeobaek_brain::proxy::{Models, NoUsage, Proxy};
    use yeobaek_core::edit::Via;
    use yeobaek_store::Store;

    use super::*;
    use crate::session::tests::edit;

    fn open_with(text: &str, purpose: &str) -> (Session, ()) {
        let s = Session::with_store(
            Path::new("/없음/본문.txt"),
            Store::open_in_memory().unwrap(),
            text,
            purpose,
        );
        (s, ())
    }

    fn proxy() -> Proxy {
        Proxy::connect(&Models {
            chat: "mock/echo".into(),
            auto: "mock/echo".into(),
            make: "mock/echo".into(),
            photo: String::new(),
        })
        .unwrap()
    }

    const BODY: &str = "긴 문맥을 받는 언어 모델은 앞부분에 놓인 정보를 덜 쓰는 경향이 있다. \
        이 글은 그 원인이 위치 인코딩의 감쇠에 있다고 본다.\n\n\
        실험에서 위치 인코딩을 바꾸면 앞부분 정확도가 크게 올랐다. 같은 실험을 다른 모델에서도 되풀이했고 \
        결과는 비슷했다. 따라서 문맥 길이를 늘리는 것만으로는 부족하고 위치를 다루는 방식을 함께 바꿔야 한다. \
        다음 절에서는 감쇠를 줄이는 세 가지 방법을 비교한다.";
    const PURPOSE: &str = "# 목적\n\n## 누가 읽나\n\n심사위원\n\n## 한 문장으로\n\n\
        긴 문맥에서 앞부분 손실은 위치 인코딩 때문이다\n\n## 다루지 않을 것\n\n학습 데이터\n\n## 연구 질문\n\n\n";

    #[test]
    fn reads_only_the_body_and_sets_it_beside_the_purpose() {
        let (mut s, _dir) = open_with(&format!("{BODY}\n[[블록 1]]\n"), PURPOSE);
        let v = s.reading_view().unwrap();
        assert!(v.done.is_none() && v.claims.is_empty());
        assert_eq!(v.rows[0].purpose.as_deref(), Some("심사위원"));
        assert!(v.rows[0].read.is_none());
        // 논문 양식: 연구 질문·기여 줄이 붙는다
        let names: Vec<&str> = v.rows.iter().map(|r| r.field.as_str()).collect();
        assert_eq!(
            names,
            [
                "누가 읽나",
                "읽고 나서 무엇을",
                "한 문장으로",
                "연구 질문",
                "기여"
            ]
        );

        let p = s.begin_reading(10).unwrap();
        assert!(
            !p.req.draft.contains("[[블록"),
            "블록 자리 줄은 글이 아니다"
        );
        assert!(!p.req.draft.contains("심사위원"), "목적은 보내지 않는다");
        let got = proxy().read(&p.req, &mut NoUsage);
        let v = s.finish_reading(&p, &got, "2026-12-23", 20).unwrap();

        assert_eq!(v.done.as_ref().unwrap().model, "echo");
        assert!(!v.stale);
        assert_eq!(v.unquoted, 1, "본문에 없는 구절을 단 주장은 버린다");
        // 첫 주장은 본문 문장을 되풀이했다 → 사용자 문장으로
        assert!(v.claims[0].said.own);
        let [a, b] = v.claims[0].range.unwrap();
        let units: Vec<u16> = s.tracker.doc().encode_utf16().collect();
        assert_eq!(String::from_utf16(&units[a..b]).unwrap(), v.claims[0].quote);
        // 한 문장으로: 모델도 첫 문장을 중심으로 읽었다
        let gist = v.rows[2].read.as_ref().unwrap();
        assert!(gist.own && gist.text.starts_with("긴 문맥을"));
        assert!(v.fit.has_topic);
        assert!(v.fit.covered.contains(&"문맥".to_string()), "{:?}", v.fit);

        // 다시 읽히면 새 읽기가 보인다
        let p = s.begin_reading(22).unwrap();
        let got = proxy().read(&p.req, &mut NoUsage);
        let v = s.finish_reading(&p, &got, "2026-12-23", 25).unwrap();
        assert_eq!(v.done.unwrap().at, 25);

        // 고쳐 쓰면 낡았다고 알리고, 사라진 구절은 자리가 없다
        let end = s.tracker.doc().encode_utf16().count();
        let old = s.tracker.doc().to_string();
        assert_eq!(old.encode_utf16().count(), end);
        s.record(
            &[edit(30, 0, &old, "완전히 다른 글입니다.", Via::Type)],
            None,
        )
        .unwrap();
        let v = s.reading_view().unwrap();
        assert!(v.stale);
        assert!(v.claims.iter().all(|c| c.range.is_none()));
        assert!(s.begin_reading(30).unwrap_err().contains("짧습니다"));
    }

    #[test]
    fn failures_are_recorded() {
        let (mut s, _dir) = open_with(BODY, "");
        let p = s.begin_reading(10).unwrap();
        let e = s
            .finish_reading(&p, &Err(BrainError::Unauthorized), "2026-12-23", 20)
            .unwrap_err();
        assert!(!e.is_empty());
        let rows = s.store.recent_events(&[kind::READ_DONE], 1).unwrap();
        assert!(
            rows[0].data.contains("인증이 끊겼습니다"),
            "{}",
            rows[0].data
        );
        assert!(s.reading_view().unwrap().done.is_none());
        // 목적이 비면 글 양식의 줄
        let names: Vec<String> = s
            .reading_view()
            .unwrap()
            .rows
            .into_iter()
            .map(|r| r.field)
            .collect();
        assert_eq!(names.last().unwrap(), "독자가 느낄 것");
    }
}
