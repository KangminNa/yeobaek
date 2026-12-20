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

#[derive(Debug, Default)]
pub struct MockBrain {
    pub calls: u32,
    /// 카드 출처로 댈 주소의 앞부분(`http://127.0.0.1:8000`)
    pub sources_at: Option<String>,
}

impl MockBrain {
    /// `mock/<모델>`의 모델 칸. 주소면 출처 자리로 쓴다
    pub fn from_model(model: &str) -> Self {
        Self {
            calls: 0,
            sources_at: (model.starts_with("http://") || model.starts_with("https://"))
                .then(|| model.trim_end_matches('/').to_string()),
        }
    }
}

impl Brain for MockBrain {
    fn name(&self) -> &str {
        "mock"
    }

    fn model(&self) -> &str {
        "echo"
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
        draft.title = format!("근거 {}의 숫자", k + 1);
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
