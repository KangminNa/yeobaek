//! 시험용 두뇌. 모델 없이 흐름을 시험한다.
//! 일부러 초안에서 가장 긴 문장을 되풀이하는 항목을 하나 섞는다. 차단 함수가 그것을 막는지 매번 확인한다.
//!
//! 차면 보내기에서는 카드 넉 장과 곧 다룰 주제 예측 하나("위치 인코딩")를 낸다:
//! 1. `sources_at`의 `/mock` 쪽을 출처로 댄 카드. 그 쪽에 [`MOCK_QUOTE`]가 있으면 남는다
//! 2. 초안을 되풀이한 카드. 차단 함수가 막는다
//! 3. 검색 결과에 없던 주소를 댄 카드. 출처 확인이 막는다
//! 4. 예측한 주제를 위해 `/mock-next` 쪽을 댄 카드(`next: 1`). 1과 같이 남는다
//!
//! 검토에서는 첫 주장에 결정적인 반박(다른 설명)과, 일부러 주장을 되풀이한 반박(차단 함수가 막는다)을 내고,
//! 나머지 주장은 약한 지적만 있는 "견딘 주장"으로 낸다.
//!
//! 설정에서 `auto = "mock/http://127.0.0.1:8000"`처럼 주소를 주면 `sources_at`이 된다. 주소가 없으면 카드를 내지 않는다.

use yeobaek_core::card::CardKind;
use yeobaek_core::guard::{Item, ItemKind};
use yeobaek_core::text::{char_len, sentences};

use crate::block::{
    BlockDraft, BlockKind, BlockMade, BlockRequest, ChartSpec, ChartType, QuoteDraft,
};
use crate::{
    AskRequest, Brain, BrainError, CardDraft, CollectPacket, Collected, Critique, Made,
    MakeRequest, NextDraft, Point, PointKind, Reply, ReviewRequest, Reviewed, SourceDraft, Usage,
};

/// 시험 쪽에 있어야 하는 구절
pub const MOCK_QUOTE: &str = "긴 문맥의 가운데 정보는 잘 쓰이지 않는다";

/// 시험 그림(48×32 PNG)
const MOCK_PNG: &str = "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";

#[derive(Debug, Default)]
pub struct MockBrain {
    pub calls: u32,
    /// 카드 출처로 댈 주소의 앞부분(`http://127.0.0.1:8000`)
    pub sources_at: Option<String>,
    /// 설정에 적은 모델 이름(`mock/other`면 other). 없으면 echo. 비교 화면에서 두 모델을 가린다
    pub name: Option<String>,
    /// 같이 쓰기에서 쓸 글. 없으면 본문의 낱말로 지어낸다
    pub say: Option<String>,
}

impl MockBrain {
    /// `mock/<모델>`의 모델 칸. 주소면 출처 자리로 쓴다
    pub fn from_model(model: &str) -> Self {
        Self {
            calls: 0,
            sources_at: (model.starts_with("http://") || model.starts_with("https://"))
                .then(|| model.trim_end_matches('/').to_string()),
            name: (!model.is_empty() && !model.contains("://")).then(|| model.to_string()),
            say: None,
        }
    }

    /// 같이 쓰기에서 이 글을 쓰는 두뇌
    pub fn saying(text: &str) -> Self {
        Self {
            say: Some(text.into()),
            ..Self::default()
        }
    }
}

impl Brain for MockBrain {
    fn name(&self) -> &str {
        "mock"
    }

    fn model(&self) -> &str {
        self.name.as_deref().unwrap_or("echo")
    }

    fn collect(&mut self, packet: &CollectPacket) -> Result<Collected, BrainError> {
        self.calls += 1;
        let Some(base) = &self.sources_at else {
            return Ok(Collected {
                usage: reply(vec![]).usage,
                ..Default::default()
            });
        };
        let page = format!("{base}/mock");
        let source = |url: &str| SourceDraft {
            title: "시험 자료".into(),
            url: url.into(),
            quote: MOCK_QUOTE.into(),
        };
        let mut cards = vec![CardDraft {
            kind: CardKind::Evidence,
            about: "가운데 정보".into(),
            summary:
                "긴 문맥에서 가운데 정보가 덜 쓰인다는 자료입니다. 이 글의 첫 주장을 받칩니다."
                    .into(),
            sources: vec![source(&page)],
            next: None,
        }];
        let draft = packet.recent.join("\n\n");
        if let Some(longest) = sentences(&draft).into_iter().max_by_key(|s| char_len(s)) {
            cards.push(CardDraft {
                kind: CardKind::Related,
                about: "되풀이".into(),
                summary: format!("{longest} 이렇게 정리할 수 있습니다."),
                sources: vec![source(&page)],
                next: None,
            });
        }
        cards.push(CardDraft {
            kind: CardKind::Counter,
            about: "지어낸 출처".into(),
            summary: "검색 결과에 없던 주소를 댄 카드입니다.".into(),
            sources: vec![source(&format!("{base}/made-up"))],
            next: None,
        });
        let ahead = format!("{base}/mock-next");
        cards.push(CardDraft {
            kind: CardKind::Evidence,
            about: "위치 인코딩".into(),
            summary: "곧 다룰 원인 설명에 쓸 자료입니다.".into(),
            sources: vec![source(&ahead)],
            next: Some(1),
        });
        Ok(Collected {
            cards,
            seen: vec![page, ahead],
            papers: Vec::new(),
            entries: Vec::new(),
            next: vec![NextDraft {
                topic: "위치 인코딩".into(),
                why: "목적에 있는데 아직 다루지 않았습니다.".into(),
                terms: vec!["위치".into(), "인코딩".into()],
            }],
            usage: Usage {
                searches: 1,
                ..reply(vec![]).usage
            },
        })
    }

    /// 요청을 그대로 드러내는 글을 쓴다(무엇이 갔는지 시험에서 보이게).
    /// 찾아 쓰기면 출처 둘을 단다: 확인될 것(`mock/http://...`의 /mock 쪽)과 지어낸 주소
    fn make(&mut self, req: &MakeRequest) -> Result<Made, BrainError> {
        self.calls += 1;
        let ask = req.instruction.trim();
        if req.research {
            let page = self
                .sources_at
                .as_ref()
                .map(|b| format!("{b}/mock"))
                .unwrap_or_else(|| "https://mock.invalid/mock".into());
            return Ok(Made {
                text: format!(
                    "\"{ask}\"에 맞춰 찾아 쓴 문단입니다. 긴 문맥에서는 가운데 정보가 덜 쓰인다[1]. 근거 없는 주장도 섞었다[2]."
                ),
                sources: vec![
                    SourceDraft {
                        title: "시험 자료".into(),
                        url: page.clone(),
                        quote: MOCK_QUOTE.into(),
                    },
                    SourceDraft {
                        title: "지어낸 자료".into(),
                        url: "https://made.up.invalid/paper".into(),
                        quote: "이 문장은 어디에도 없다 지어낸 인용이다".into(),
                    },
                ],
                seen: vec![page],
                usage: Usage {
                    input: 10,
                    output: 5,
                    searches: 1,
                    ..Default::default()
                },
                ..Default::default()
            });
        }
        let text = match (&req.target, &req.previous) {
            (_, Some(p)) => format!("{} ({ask}에 맞춰 고침)", p.text),
            (Some(t), None) => format!("{} ({ask}에 맞춰 다듬음)", t.trim()),
            (None, None) => format!("시험 두뇌가 쓴 문단입니다. 요청은 \"{ask}\"였습니다."),
        };
        Ok(Made {
            text,
            usage: Usage {
                input: 10,
                output: 5,
                ..Default::default()
            },
            ..Default::default()
        })
    }

    /// 블록: 숫자가 둘 이상 있는 첫 근거의 숫자로 행을 만들고, 지어낸 행 하나를 섞는다(확인에서 버려진다).
    /// 요청에 "선"이 있으면 선 도표, "로그"가 있으면 로그 축. 인용은 첫 근거의 첫 문장
    /// 작은 그림(48×32 PNG). 요청에 "깨진"이 있으면 그림이 아닌 바이트, "거절"이 있으면 거절
    fn paint(&mut self, prompt: &str) -> Result<crate::block::Painted, BrainError> {
        use base64::Engine as _;
        self.calls += 1;
        if prompt.contains("거절") {
            return Err(BrainError::Refused);
        }
        let bytes = if prompt.contains("깨진") {
            b"<html>not a picture</html>".to_vec()
        } else {
            base64::engine::general_purpose::STANDARD
                .decode(MOCK_PNG)
                .expect("시험 그림")
        };
        Ok(crate::block::Painted {
            picture: crate::block::Picture {
                bytes,
                mime: "image/png".into(),
            },
            usage: reply(vec![]).usage,
        })
    }

    fn block(&mut self, req: &BlockRequest) -> Result<BlockMade, BrainError> {
        self.calls += 1;
        let ask = req.instruction.as_str();
        let usage = reply(vec![]).usage;
        let mut draft = BlockDraft {
            ok: true,
            ..Default::default()
        };
        if req.kind == BlockKind::Quote {
            match req.evidence.first() {
                Some(e) => {
                    let text = e.text.trim();
                    let end = text.find(". ").map(|i| i + 1).unwrap_or(text.len());
                    draft.title = e.title.clone();
                    draft.quote = Some(QuoteDraft {
                        text: text[..end].to_string(),
                        source: 1,
                    });
                }
                None => {
                    draft.ok = false;
                    draft.why = "인용할 근거가 없습니다".into();
                }
            }
            return Ok(BlockMade { draft, usage });
        }
        let found = req
            .evidence
            .iter()
            .position(|e| crate::scholar::numbers(&e.text).len() >= 2);
        let Some(k) = found else {
            draft.ok = false;
            draft.why = "숫자가 있는 근거가 없습니다".into();
            return Ok(BlockMade { draft, usage });
        };
        let nums = crate::scholar::numbers(&req.evidence[k].text);
        draft.title = format!("{}의 숫자", req.evidence[k].title.trim());
        draft.columns = vec!["항목".into(), "값".into()];
        // 행 이름에 숫자를 쓰면 그 숫자도 근거에 있어야 한다
        for (name, n) in ["첫째", "둘째", "셋째"].iter().zip(nums.iter()) {
            draft.rows.push(vec![name.to_string(), n.clone()]);
            draft.row_sources.push(k + 1);
        }
        draft.rows.push(vec!["지어낸 값".into(), "999.9".into()]);
        draft.row_sources.push(k + 1);
        if req.kind == BlockKind::Chart {
            draft.chart = Some(ChartSpec {
                kind: if ask.contains('선') {
                    ChartType::Line
                } else {
                    ChartType::Bar
                },
                x: 0,
                y: vec![1],
                log: ask.contains("로그"),
            });
        }
        Ok(BlockMade { draft, usage })
    }

    /// 맥락 없이 읽기: 본문에서 낱말과 문장을 짚는다. 일부러 섞는다:
    /// 첫 문장을 되풀이한 주장(→ 본문 문장으로), 본문에 없는 구절을 단 주장(→ 버림), 빈 칸(물음)
    fn read(
        &mut self,
        req: &crate::reading::ReadRequest,
    ) -> Result<crate::reading::ReadMade, BrainError> {
        use crate::reading::{RawClaim, ReadDraft, ReadMade};
        self.calls += 1;
        let words = yeobaek_core::keyword::keywords(&req.draft);
        let top: Vec<&str> = words.iter().take(3).map(String::as_str).collect();
        let long: Vec<String> = sentences(&req.draft)
            .into_iter()
            .filter(|s| char_len(s) >= 15)
            .take(3)
            .collect();
        let mut claims: Vec<RawClaim> = long
            .iter()
            .enumerate()
            .map(|(i, s)| RawClaim {
                claim: if i == 0 {
                    s.clone()
                } else {
                    let kw = yeobaek_core::keyword::keywords(s);
                    format!(
                        "{}에 대해 말한다",
                        kw.first().map_or("무언가", String::as_str)
                    )
                },
                quote: s.chars().take(30).collect(),
            })
            .collect();
        claims.push(RawClaim {
            claim: "본문에 없는 주장".into(),
            quote: "이 구절은 본문 어디에도 없습니다".into(),
        });
        Ok(ReadMade {
            draft: ReadDraft {
                reader: "이 주제를 처음 접하는 독자".into(),
                after: format!(
                    "{}이(가) 무엇인지 알게 된다.",
                    top.first().unwrap_or(&"주제")
                ),
                gist: long.first().cloned().unwrap_or_default(),
                question: String::new(),
                contribution: format!("{} 사이의 관계를 보여 준다.", top.join(", ")),
                feeling: "더 읽어 보고 싶다.".into(),
                claims,
            },
            usage: Usage {
                input: char_len(&req.draft) as u64,
                output: 120,
                ..Default::default()
            },
        })
    }

    /// 쓸거리 추천: 마지막 재료와 첫 재료에서. 일부러 섞는다: 끝맺은 문장, 없는 번호(→ 버림),
    /// 재료에 없는 숫자와 없는 출처(→ `[확인 필요]`). 다시 쓰기면 부탁한 말을 글에 그대로 드러낸다
    fn beside(
        &mut self,
        req: &crate::beside::BesideRequest,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<(String, Usage), BrainError> {
        self.calls += 1;
        let text = self.say.clone().unwrap_or_else(|| {
            let line = req.base.materials.iter().rev().map(|m| &m.text);
            let word = line
                .flat_map(|t| yeobaek_core::keyword::keywords(t))
                .nth(req.mine.len())
                .unwrap_or_else(|| "이 대목".into());
            format!("옆에서 {word} 쪽을 먼저 본다. 순서를 바꾸면 {word}에 딸린 물음도 달라진다.")
        });
        // 반만 쓴 것, 다 쓴 것 두 번
        let half = text.chars().count() / 2;
        on_text(&text.chars().take(half).collect::<String>());
        on_text(&text);
        Ok((text, reply(vec![]).usage))
    }

    fn suggest(
        &mut self,
        req: &crate::suggest::SuggestRequest,
    ) -> Result<crate::suggest::SuggestMade, BrainError> {
        use crate::suggest::{MaterialKind, RawSuggestion, SuggestDraft, SuggestMade};
        self.calls += 1;
        let n = req.materials.len();
        let word = |i: usize| {
            let kw = yeobaek_core::keyword::keywords(&req.materials[i].text);
            kw.first().cloned().unwrap_or_else(|| "이 부분".into())
        };
        // 마지막 본문 문단 뒤에
        let after = req
            .materials
            .iter()
            .rposition(|m| matches!(m.kind, MaterialKind::Paragraph | MaterialKind::Here))
            .map_or(0, |i| i as i64 + 1);
        let raw = |what: String, basis: Vec<i64>, text: String| RawSuggestion {
            what,
            why: "본문에서 아직 다루지 않았다".into(),
            basis,
            after,
            text,
        };
        let items = if let Some(r) = &req.rewrite {
            let ask = if r.ask.is_empty() {
                "다르게"
            } else {
                &r.ask
            };
            vec![RawSuggestion {
                what: r.what.clone(),
                why: r.why.clone(),
                basis: r.basis.iter().map(|n| *n as i64).collect(),
                after: r.after.unwrap_or(0) as i64,
                text: format!(
                    "다시 쓴 추천 글({ask})이다. 앞의 글은 {}자였다.",
                    char_len(&r.text)
                ),
            }]
        } else {
            let mut items = vec![
                raw(
                    "이 추천은 끝맺은 문장이다".into(),
                    vec![1],
                    "버릴 글".into(),
                ),
                raw(
                    "없는 재료에 기댄 추천".into(),
                    vec![n as i64 + 5],
                    "버릴 글".into(),
                ),
            ];
            if n > 0 {
                let turn = req.already.len() + 1;
                let (last, first) = (word(n - 1), word(0));
                items.push(raw(
                    format!("{last} 사례 {turn}"),
                    vec![n as i64],
                    format!(
                        "{last} 이야기를 꺼낼 차례다. [그때 본 것]이 먼저 떠오른다. 자료는 이렇게 말한다[{n}]. 987명이 그랬다."
                    ),
                ));
                items.push(raw(
                    format!("왜 {first}인가? ({turn})"),
                    vec![1],
                    format!("왜 하필 {first}이었을까. 까닭은 [들은 말]에 있다."),
                ));
            }
            items
        };
        Ok(SuggestMade {
            draft: SuggestDraft { items },
            usage: Usage {
                input: char_len(&req.draft) as u64,
                output: 60,
                ..Default::default()
            },
        })
    }

    /// 자료원 관리: 이름이 말에 있으면 뒤따르는 낱말로 짐작한다. 일부러 섞는다: 없는 자료원(→ 버림)
    fn manage(
        &mut self,
        req: &crate::manage::ManageRequest,
    ) -> Result<crate::manage::ManageMade, BrainError> {
        use crate::manage::{Action, ManageDraft, ManageMade, RawChange};
        self.calls += 1;
        let raw = |action, source: &str, value, address| RawChange {
            action,
            source: source.into(),
            value,
            address,
            name: String::new(),
        };
        let has = |w: &str| req.ask.contains(w);
        let mut changes = Vec::new();
        for s in &req.sources {
            if !has(&s.name) {
                continue;
            }
            for (word, action, value) in [
                ("꺼", Action::Off, 0),
                ("켜", Action::On, 0),
                ("지워", Action::Remove, 0),
                ("하루마다", Action::Every, 24),
            ] {
                if has(word) {
                    changes.push(raw(action, &s.id, value, 0));
                }
            }
        }
        for n in 1..=req.urls.len() {
            changes.push(raw(Action::Add, "", 0, n as i64));
        }
        let note = if changes.is_empty() {
            "어느 자료 찾는 곳을 어떻게 바꿀지 알려 주세요."
        } else {
            ""
        };
        changes.push(raw(Action::Off, "지어낸-자료원", 0, 0));
        Ok(ManageMade {
            draft: ManageDraft {
                changes,
                note: note.into(),
            },
            usage: Usage {
                input: char_len(&req.ask) as u64,
                output: 40,
                ..Default::default()
            },
        })
    }

    fn review(&mut self, req: &ReviewRequest) -> Result<Reviewed, BrainError> {
        self.calls += 1;
        let critiques = req
            .claims
            .iter()
            .enumerate()
            .map(|(i, claim)| {
                if i == 0 {
                    Critique {
                        claim: 1,
                        holds: false,
                        points: vec![
                            Point {
                                kind: PointKind::Alternative,
                                text: "같은 결과를 학습 데이터의 문서 길이 분포로도 설명할 수 있습니다."
                                    .into(),
                            },
                            Point {
                                kind: PointKind::Overgeneralization,
                                text: format!("{} 이렇게 볼 수도 있습니다.", claim.trim()),
                            },
                        ],
                        conditions: vec!["두 설명을 가를 실험에서도 같은 차이가 나야 합니다.".into()],
                    }
                } else {
                    Critique {
                        claim: i + 1,
                        holds: true,
                        points: vec![Point {
                            kind: PointKind::VagueDefinition,
                            text: "핵심 용어의 범위를 한 번 정해 두면 더 단단합니다.".into(),
                        }],
                        conditions: vec!["용어를 앞 절과 같은 뜻으로 써야 합니다.".into()],
                    }
                }
            })
            .collect();
        Ok(Reviewed {
            critiques,
            usage: reply(vec![]).usage,
        })
    }

    fn ask(&mut self, req: &AskRequest) -> Result<Reply, BrainError> {
        self.calls += 1;
        // 받은 맥락 중 글 본문(두뇌가 실제로 본 글)에서 되풀이할 문장을 고른다
        let seen: Vec<&str> = req
            .context
            .iter()
            .filter(|c| matches!(c.tag.as_str(), "near" | "draft"))
            .map(|c| c.body.as_str())
            .collect();
        Ok(reply(items_for(&seen.join("\n\n"))))
    }
}

/// 시험용 두뇌도 사용량을 낸다(입력 10, 출력 5). 프록시의 기록 흐름을 네트워크 없이 시험하려고
fn reply(items: Vec<Item>) -> Reply {
    Reply {
        items,
        usage: Usage {
            input: 10,
            output: 5,
            ..Default::default()
        },
    }
}

fn items_for(draft: &str) -> Vec<Item> {
    let mut items = vec![
        Item {
            kind: ItemKind::Gap,
            text: "이 문단의 주장을 받치는 수치가 아직 없습니다. 어떤 자료에서 가져올지 정해야 합니다.".into(),
        },
        Item {
            kind: ItemKind::Check,
            text: "용어 정의가 앞 절과 같은지 확인하세요.".into(),
        },
    ];
    if let Some(longest) = sentences(draft).into_iter().max_by_key(|s| char_len(s)) {
        items.push(Item {
            kind: ItemKind::Info,
            text: format!("{longest} 이렇게 정리할 수 있습니다."),
        });
    }
    items
}
