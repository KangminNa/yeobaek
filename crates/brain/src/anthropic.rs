//! Anthropic 연결. 공식 SDK(`anthropic` 크레이트)로 Messages API를 부른다.
//!
//! - 키: 여백이 OS 키체인에 넣은 키가 먼저다([`crate::keys`]). 없으면 SDK가 찾는 순서 그대로(`ANTHROPIC_API_KEY`, `ant auth login` 프로필 등).
//!   OS 키체인은 9단계(첫 실행)에서 붙인다.
//! - 형식(묻기): 구조화 출력(`output_config.format`)으로 [`wire::schema`]를 강제하고, 받은 글은 [`wire::parse_items`]로 다시 확인한다.
//! - 형식(차면 보내기): 웹 검색 서버 도구(`web_search_20260318`)를 쓴다. 검색 결과에는 인용이 붙는데
//!   인용과 구조화 출력은 함께 쓸 수 없어서(400), JSON만 내라고 지시하고 [`wire::parse_cards`]가 엄격하게 읽는다.
//!   서버 쪽 검색 반복이 한도에 닿으면 `pause_turn`으로 멈추므로 답을 그대로 붙여 다시 보낸다(최대 [`MAX_RESUMES`]번).
//!   검색 결과에 나온 주소를 모아 [`Collected::seen`]으로 넘긴다. 출처 확인이 이것과 대조한다.
//! - 거절 시 다른 모델로 넘기는 서버 기능(`fallbacks`)은 켜지 않는다. 원칙 "몰래 두뇌를 바꾸지 않는다" 때문이다.
//!
//! SDK는 비동기다. 지금 `Brain` 트레이트는 동기라서 안에 작은 tokio 런타임을 두고 `block_on`으로 부른다.
//! 그래서 이미 tokio 런타임 안(Tauri 명령 등)에서는 `spawn_blocking`으로 감싸서 불러야 한다.

use std::sync::Arc;

use anthropic::error::{RequestError, StreamError};
use anthropic::types::messages::{
    ContentBlock, ContentBlockParam, EffortLevel, JsonOutputFormat, Message, MessageContentParam,
    MessageCreateParams, MessageCreateParamsContainer, MessageParam, OutputConfig, StopReason,
    Tool, ToolInputSchema, WebSearchTool20260318, WebSearchToolResultBlockContent,
};
use anthropic::types::models::ModelListParams;
use anthropic::{ApiErrorKind, CallError, Client};
use serde_json::json;

use crate::keys::{self, KeyStore, Secret};
use crate::reference::{self, Entry, Finder, INDICATORS, References, Spot};
use crate::scholar::{self, Indexes, Paper, Scholar};
use crate::{
    AskRequest, Brain, BrainError, CollectPacket, Collected, Made, MakeRequest, Reply,
    ReviewRequest, Reviewed, Usage, wire,
};

/// 패널 답은 짧다. 생각(adaptive thinking)도 이 안에 들어가므로 넉넉히 둔다
const MAX_TOKENS: i64 = 16_000;
/// 한 번의 차면 보내기에서 검색할 수 있는 횟수
const MAX_SEARCHES: i64 = 5;
/// `pause_turn`을 이어 보내는 최대 횟수
pub const MAX_RESUMES: usize = 5;
/// 한 번의 호출에서 학술 색인을 찾을 수 있는 횟수
pub const MAX_PAPER_SEARCHES: usize = 4;
/// 학술 검색 한 번에 돌려주는 논문 수
const PAPERS_PER_SEARCH: usize = 6;
/// 학술 검색 도구 이름
pub const PAPER_TOOL: &str = "search_papers";
/// 백과·책 찾기, 통계 도구 이름. 둘을 합쳐 한 호출에 [`MAX_REFERENCE_SEARCHES`]번
pub const REFERENCE_TOOL: &str = "search_references";
pub const STATISTICS_TOOL: &str = "get_statistics";
pub const MAX_REFERENCE_SEARCHES: usize = 4;

pub struct AnthropicBrain {
    client: Client,
    model: String,
    effort: EffortLevel,
    rt: tokio::runtime::Runtime,
    /// 학술 색인(2등급). 있으면 수집과 찾아 쓰기에 `search_papers` 도구를 준다
    scholar: Option<Arc<dyn Scholar>>,
    /// 백과·책·통계
    finder: Option<Arc<dyn Finder>>,
    /// 지난 부름에 든 양([`Brain::spent`])
    spent: Usage,
}

impl AnthropicBrain {
    /// 키체인에 여백이 넣은 키가 있으면 그것을, 없으면 SDK가 환경에서 찾은 것을 쓴다.
    /// 키체인을 열지 못해도 환경으로 간다(터미널, 개발용)
    pub fn connect(model: impl Into<String>, keys: &dyn KeyStore) -> Result<Self, BrainError> {
        Ok(Self::with_client(client(keys)?, model)?
            .with_scholar(Arc::new(Indexes::new()?))
            .with_finder(Arc::new(References::new()?)))
    }

    pub fn with_scholar(mut self, scholar: Arc<dyn Scholar>) -> Self {
        self.scholar = Some(scholar);
        self
    }

    pub fn with_finder(mut self, finder: Arc<dyn Finder>) -> Self {
        self.finder = Some(finder);
        self
    }

    /// 수집·찾아 쓰기에 줄 도구: 학술 색인(있으면) 먼저, 웹 검색
    fn tools(&self, params: MessageCreateParams) -> MessageCreateParams {
        let params = match &self.scholar {
            // 모두 껐거나 오늘 횟수를 다 썼으면 도구를 주지 않는다
            Some(s) if s.ready() => params.add_tool(paper_tool()),
            _ => params,
        };
        let params = match &self.finder {
            Some(f) => {
                let places = f.places();
                let params = if places.is_empty() {
                    params
                } else {
                    params.add_tool(reference_tool(&places))
                };
                if f.statistics_ready() {
                    params.add_tool(statistics_tool())
                } else {
                    params
                }
            }
            None => params,
        };
        params.add_tool(WebSearchTool20260318::new().max_uses(MAX_SEARCHES))
    }

    /// 만든 클라이언트를 쓴다. 시험에서 가짜 서버를 가리킬 때
    pub fn with_client(client: Client, model: impl Into<String>) -> Result<Self, BrainError> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| BrainError::Unavailable(e.to_string()))?;
        Ok(Self {
            client,
            model: model.into(),
            effort: EffortLevel::Medium,
            rt,
            scholar: None,
            finder: None,
            spent: Usage::default(),
        })
    }

    /// 키가 맞는지 본다(모델 목록 한 쪽. 토큰을 쓰지 않는다).
    /// 401만 "키가 틀림"이다. 403은 키는 맞는데 권한이 없거나 중간 프록시가 막은 것이라 키 탓으로 보지 않는다
    pub fn check(&self) -> Result<(), BrainError> {
        self.rt
            .block_on(async {
                self.client
                    .models()
                    .list(ModelListParams::new().limit(1))
                    .await
            })
            .map(|_| ())
            .map_err(|e| match &e {
                CallError::Api(api) if api.kind() == ApiErrorKind::PermissionDenied => {
                    BrainError::Unavailable(format!("권한 오류 ({})", api.status()))
                }
                _ => map_error(e),
            })
    }

    /// 메시지 하나를 보내고, 쓴 양을 더해 둔다
    fn send(&mut self, params: &MessageCreateParams) -> Result<Message, BrainError> {
        let message = self
            .rt
            .block_on(async { self.client.messages().create(params).await })
            .map_err(map_error)?;
        self.spent.add(&usage(&message));
        Ok(message)
    }

    /// 글을 쓰는 대로 받는다. 지금까지의 글을 통째로 알린다
    fn along(
        &mut self,
        system: &str,
        user: String,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<(String, Usage), BrainError> {
        let params =
            MessageCreateParams::new(self.model.clone(), [MessageParam::user(user)], MAX_TOKENS)
                .system(system)
                .output_config(OutputConfig::new().effort(self.effort.clone()));
        let message = self.rt.block_on(async {
            let mut stream = self
                .client
                .messages()
                .create_stream(params)
                .accumulate()
                .await
                .map_err(map_error)?;
            let mut text = String::new();
            while let Some(event) = stream.try_next().await.map_err(cut_off)? {
                if let Some(t) = event.text_delta() {
                    text.push_str(t);
                    on_text(&text);
                }
            }
            stream.final_message().await.map_err(cut_off)
        })?;
        let used = usage(&message);
        self.spent.add(&used);
        stopped(&message)?;
        Ok((final_text(&message), used))
    }

    fn call(&mut self, user: String) -> Result<Reply, BrainError> {
        let params =
            MessageCreateParams::new(self.model.clone(), [MessageParam::user(user)], MAX_TOKENS)
                .system(wire::SYSTEM)
                .output_config(
                    OutputConfig::new()
                        .effort(self.effort.clone())
                        .format(JsonOutputFormat::new(wire::schema())),
                );
        let message = self.send(&params)?;
        read(&message)
    }

    /// 검토: 구조화 출력으로 받는다(검색 없음)
    fn judge(&mut self, user: String) -> Result<Reviewed, BrainError> {
        let params =
            MessageCreateParams::new(self.model.clone(), [MessageParam::user(user)], MAX_TOKENS)
                .system(wire::REVIEW_SYSTEM)
                .output_config(
                    OutputConfig::new()
                        .effort(self.effort.clone())
                        .format(JsonOutputFormat::new(wire::review_schema())),
                );
        let message = self.send(&params)?;
        stopped(&message)?;
        Ok(Reviewed {
            critiques: wire::parse_review(&final_text(&message))?,
            usage: usage(&message),
        })
    }

    /// 블록: 구조화 출력으로 데이터와 명세를 받는다(검색 없음)
    fn shape(&mut self, user: String) -> Result<crate::block::BlockMade, BrainError> {
        let params =
            MessageCreateParams::new(self.model.clone(), [MessageParam::user(user)], MAX_TOKENS)
                .system(crate::block::BLOCK_SYSTEM)
                .output_config(
                    OutputConfig::new()
                        .effort(self.effort.clone())
                        .format(JsonOutputFormat::new(crate::block::block_schema())),
                );
        let message = self.send(&params)?;
        stopped(&message)?;
        Ok(crate::block::BlockMade {
            draft: crate::block::parse_block(&final_text(&message))?,
            usage: usage(&message),
        })
    }

    /// 도구 없이 한 번 묻고 구조화 출력으로 받는다(글만 읽기, 자료원 관리)
    fn structured(
        &mut self,
        system: &str,
        user: String,
        schema: serde_json::Value,
    ) -> Result<(String, Usage), BrainError> {
        let params =
            MessageCreateParams::new(self.model.clone(), [MessageParam::user(user)], MAX_TOKENS)
                .system(system)
                .output_config(
                    OutputConfig::new()
                        .effort(self.effort.clone())
                        .format(JsonOutputFormat::new(schema)),
                );
        let message = self.send(&params)?;
        stopped(&message)?;
        Ok((final_text(&message), usage(&message)))
    }

    /// 써줘: 그냥 쓰기는 형식 없이 글을 받는다. 찾아 쓰기는 웹 검색을 켜고 JSON(글 + 출처)을 받는다
    fn write(&mut self, user: String, research: bool) -> Result<Made, BrainError> {
        if !research {
            let params = MessageCreateParams::new(
                self.model.clone(),
                [MessageParam::user(user)],
                MAX_TOKENS,
            )
            .system(wire::MAKE_SYSTEM)
            .output_config(OutputConfig::new().effort(self.effort.clone()));
            let message = self.send(&params)?;
            stopped(&message)?;
            return Ok(Made {
                text: final_text(&message),
                usage: usage(&message),
                ..Default::default()
            });
        }
        let system = format!("{}{}", wire::MAKE_SYSTEM, wire::MAKE_RESEARCH);
        let params = self.tools(
            MessageCreateParams::new(self.model.clone(), [MessageParam::user(user)], MAX_TOKENS)
                .system(system)
                .output_config(OutputConfig::new().effort(self.effort.clone())),
        );
        let found = self.search(params)?;
        let (text, sources) = wire::parse_made(&final_text(&found.message))?;
        Ok(Made {
            text,
            sources,
            seen: found.seen,
            papers: found.papers,
            entries: found.entries,
            usage: found.usage,
            ..Default::default()
        })
    }

    /// 차면 보내기: 웹 검색을 켜고, `pause_turn`이면 이어 보낸다
    fn gather(&mut self, user: String) -> Result<Collected, BrainError> {
        let params = self.tools(
            MessageCreateParams::new(self.model.clone(), [MessageParam::user(user)], MAX_TOKENS)
                .system(wire::COLLECT_SYSTEM)
                .output_config(OutputConfig::new().effort(self.effort.clone())),
        );
        let found = self.search(params)?;
        let (cards, next) = wire::parse_cards(&final_text(&found.message))?;
        Ok(Collected {
            cards,
            next,
            seen: found.seen,
            papers: found.papers,
            entries: found.entries,
            usage: found.usage,
        })
    }

    /// 검색 도구를 켠 호출.
    /// - 서버 쪽 웹 검색이 한도에 닿아 `pause_turn`으로 멈추면 답을 그대로 붙여 이어 보낸다.
    /// - 학술 검색(`search_papers`)을 부르면(`tool_use`) 여기서 색인을 찾아 결과를 돌려주고 이어 보낸다.
    ///
    /// 마지막 답, 검색 결과에 나온 주소(웹, 논문), 찾은 논문, 모든 차례의 사용량 합을 돌려준다
    fn search(&mut self, mut params: MessageCreateParams) -> Result<Searched, BrainError> {
        let mut seen = Vec::new();
        let mut papers: Vec<Paper> = Vec::new();
        let mut entries: Vec<Entry> = Vec::new();
        let mut reference_searches = 0;
        let mut total = Usage::default();
        let mut resumes = 0;
        let mut paper_searches = 0;
        let mut tool_rounds = 0;
        loop {
            let message = self.send(&params)?;
            total.add(&usage(&message));
            seen_urls(&message, &mut seen);
            let more = matches!(
                message.stop_reason,
                Some(StopReason::PauseTurn | StopReason::ToolUse)
            );
            if !more {
                stopped(&message)?;
                return Ok(Searched {
                    message,
                    seen,
                    papers,
                    entries,
                    usage: total,
                });
            }
            // 웹 검색 멈춤(pause_turn)과 학술 검색 차례를 따로 센다. 학술 검색은 한도 뒤에도 한 번은 "한도" 답을 준다
            let (count, limit) = if message.stop_reason == Some(StopReason::PauseTurn) {
                (&mut resumes, MAX_RESUMES)
            } else {
                (
                    &mut tool_rounds,
                    MAX_PAPER_SEARCHES + MAX_REFERENCE_SEARCHES + 1,
                )
            };
            if *count >= limit {
                return Err(BrainError::Malformed(
                    "검색이 끝나지 않아 멈췄습니다".into(),
                ));
            }
            *count += 1;
            // 학술 검색 부탁에 답한다(이 컴퓨터에서 색인을 찾는다)
            let mut results: Vec<ContentBlockParam> = Vec::new();
            if message.stop_reason == Some(StopReason::ToolUse) {
                for block in &message.content {
                    let ContentBlock::ToolUse(t) = block else {
                        continue;
                    };
                    let reply: Result<String, String> = match t.name.as_str() {
                        PAPER_TOOL if paper_searches >= MAX_PAPER_SEARCHES => {
                            Err("학술 검색 한도에 닿았습니다. 찾은 것으로 답하세요".into())
                        }
                        PAPER_TOOL => {
                            paper_searches += 1;
                            self.find_papers(t.input["query"].as_str().unwrap_or(""))
                                .map(|found| {
                                    let out = scholar::results_for_brain(&found);
                                    for p in found {
                                        see(&mut seen, p.url());
                                        if !papers.iter().any(|k| k.id == p.id) {
                                            papers.push(p);
                                        }
                                    }
                                    out
                                })
                        }
                        REFERENCE_TOOL | STATISTICS_TOOL
                            if reference_searches >= MAX_REFERENCE_SEARCHES =>
                        {
                            Err("찾기 한도에 닿았습니다. 찾은 것으로 답하세요".into())
                        }
                        name @ (REFERENCE_TOOL | STATISTICS_TOOL) => {
                            reference_searches += 1;
                            self.find_entries(name, &t.input).map(|found| {
                                let out = reference::results_for_brain(&found);
                                for e in found {
                                    see(&mut seen, e.url.clone());
                                    if !entries.contains(&e) {
                                        entries.push(e);
                                    }
                                }
                                out
                            })
                        }
                        other => Err(format!("모르는 도구입니다: {other}")),
                    };
                    let block = match reply {
                        Ok(out) => ContentBlockParam::tool_result(t.id.clone(), out),
                        Err(why) => {
                            let mut r = ContentBlockParam::tool_result(t.id.clone(), why);
                            if let ContentBlockParam::ToolResult(tr) = &mut r {
                                tr.is_error = Some(true);
                            }
                            r
                        }
                    };
                    results.push(block);
                }
            }
            // 검색 도구가 쓰는 실행 칸을 이어 쓴다. 없으면 이어진 차례가 새 칸에서 돈다
            if let Some(c) = &message.container {
                params = params.container(MessageCreateParamsContainer::String(c.id.clone()));
            }
            // 받은 답을 그대로 붙인다. "계속"같은 글을 더하지 않는다
            params = params.add_message(message);
            if !results.is_empty() {
                params =
                    params.add_message(MessageParam::user(MessageContentParam::Blocks(results)));
            }
        }
    }

    fn find_papers(&self, query: &str) -> Result<Vec<Paper>, String> {
        let scholar = self.scholar.as_ref().ok_or("학술 색인을 쓸 수 없습니다")?;
        scholar.search(query, PAPERS_PER_SEARCH)
    }

    fn find_entries(&self, tool: &str, input: &serde_json::Value) -> Result<Vec<Entry>, String> {
        let finder = self
            .finder
            .as_ref()
            .ok_or("자료 찾는 곳을 쓸 수 없습니다")?;
        let get = |k: &str| input[k].as_str().unwrap_or("");
        if tool == STATISTICS_TOOL {
            return finder.statistics(get("indicator"), get("country"));
        }
        finder.search(get("where"), get("query"))
    }
}

fn see(seen: &mut Vec<String>, url: String) {
    if !seen.contains(&url) {
        seen.push(url);
    }
}

struct Searched {
    message: Message,
    seen: Vec<String>,
    papers: Vec<Paper>,
    entries: Vec<Entry>,
    usage: Usage,
}

/// 학술 검색 도구. 검색어만 받는다(사용자의 글은 색인으로 가지 않는다)
fn paper_tool() -> Tool {
    let schema = ToolInputSchema::from_raw(json!({
        "type": "object",
        "properties": {
            "query": {
                "type": "string",
                "maxLength": 120,
                "description": "찾을 말: 낱말 몇 개(12개까지). 논문 제목이나 초록에 나올 영어 낱말이 가장 잘 찾힌다(예: lost in the middle long context). 사용자 글의 문장을 그대로 넣지 않는다"
            }
        },
        "required": ["query"]
    }));
    Tool::new(PAPER_TOOL, schema).description(
        "학술 색인에서 논문을 찾는다. 결과의 url, 제목, 연도, 학술지, 초록을 준다. \
         철회된 논문은 빠져 있다. 논문을 출처로 쓸 때는 결과의 url을 그대로 쓰고, quote는 초록에서 그대로 옮긴다."
            .to_string(),
    )
}

/// 백과·책 찾기. 지금 켜진 곳만 고를 수 있다
fn reference_tool(places: &[Spot]) -> Tool {
    let names: Vec<&str> = places.iter().map(|p| p.name.as_str()).collect();
    let abouts: Vec<String> = places
        .iter()
        .map(|p| format!("{}: {}", p.name, p.about))
        .collect();
    let schema = ToolInputSchema::from_raw(json!({
        "type": "object",
        "properties": {
            "where": { "type": "string", "enum": names, "description": abouts.join("\n") },
            "query": {
                "type": "string",
                "maxLength": 120,
                "description": "찾을 말: 낱말 몇 개. 사용자 글의 문장을 그대로 넣지 않는다"
            }
        },
        "required": ["where", "query"]
    }));
    Tool::new(REFERENCE_TOOL, schema).description(
        "백과, 책 목록, 사용자가 등록한 곳에서 찾는다. 결과의 url, 제목, 글(text)을 준다. \
         사용자가 등록한 곳은 사용자가 이 글에 쓰려고 고른 곳이니 이름이 주제와 맞으면 먼저 찾는다. \
         quote는 text의 구절을 그대로 옮긴다. text가 값이나 책 정보를 담은 한 줄이면 그 줄 전체를 옮긴다."
            .to_string(),
    )
}

/// 나라별 통계
fn statistics_tool() -> Tool {
    let ids: Vec<&str> = INDICATORS.iter().map(|(id, _)| *id).collect();
    let names: Vec<String> = INDICATORS
        .iter()
        .map(|(id, name)| format!("{id} {name}"))
        .collect();
    let schema = ToolInputSchema::from_raw(json!({
        "type": "object",
        "properties": {
            "indicator": { "type": "string", "enum": ids, "description": names.join(", ") },
            "country": { "type": "string", "description": "ISO 부호 세 글자(KOR, USA). 세계 전체는 WLD" }
        },
        "required": ["indicator", "country"]
    }));
    Tool::new(STATISTICS_TOOL, schema).description(
        "세계은행의 나라별 통계(값이 있는 최근 10년)를 준다. text는 한 줄에 한 해다. \
         quote는 쓸 해의 줄 전체를 그대로 옮긴다."
            .to_string(),
    )
}

/// 거절과 길이 한도는 답으로 쓰지 않는다
fn stopped(message: &Message) -> Result<(), BrainError> {
    match message.stop_reason {
        Some(StopReason::Refusal) => Err(BrainError::Refused),
        Some(StopReason::MaxTokens) => Err(BrainError::Malformed(
            "답이 길이 한도에서 잘렸습니다".into(),
        )),
        _ => Ok(()),
    }
}

/// 마지막 도구 블록 뒤의 글. 검색 중간에 한 말은 버리고 끝에 낸 JSON만 읽는다
fn final_text(message: &Message) -> String {
    let mut tail = String::new();
    for block in &message.content {
        match block {
            ContentBlock::Text(t) => tail.push_str(&t.text),
            b if matches!(b.kind(), "thinking" | "redacted_thinking") => {}
            _ => tail.clear(),
        }
    }
    tail
}

/// 검색 결과에 실제로 나온 주소를 모은다
fn seen_urls(message: &Message, seen: &mut Vec<String>) {
    for block in &message.content {
        if let ContentBlock::WebSearchToolResult(r) = block
            && let WebSearchToolResultBlockContent::Results(results) = &r.content
        {
            for hit in results {
                if !seen.contains(&hit.url) {
                    seen.push(hit.url.clone());
                }
            }
        }
    }
}

impl Brain for AnthropicBrain {
    fn name(&self) -> &str {
        "anthropic"
    }

    fn model(&self) -> &str {
        &self.model
    }

    fn spent(&mut self) -> Usage {
        std::mem::take(&mut self.spent)
    }

    fn collect(&mut self, packet: &CollectPacket) -> Result<Collected, BrainError> {
        self.gather(wire::collect_message(packet))
    }

    fn make(&mut self, req: &MakeRequest) -> Result<Made, BrainError> {
        self.write(wire::make_message(req), req.research)
    }

    fn review(&mut self, req: &ReviewRequest) -> Result<Reviewed, BrainError> {
        self.judge(wire::review_message(req))
    }

    fn block(
        &mut self,
        req: &crate::block::BlockRequest,
    ) -> Result<crate::block::BlockMade, BrainError> {
        self.shape(crate::block::block_message(req))
    }

    fn read(
        &mut self,
        req: &crate::reading::ReadRequest,
    ) -> Result<crate::reading::ReadMade, BrainError> {
        use crate::reading;
        let (text, usage) = self.structured(
            reading::READ_SYSTEM,
            reading::read_message(req),
            reading::read_schema(),
        )?;
        Ok(reading::ReadMade {
            draft: reading::parse_read(&text)?,
            usage,
        })
    }

    fn suggest(
        &mut self,
        req: &crate::suggest::SuggestRequest,
    ) -> Result<crate::suggest::SuggestMade, BrainError> {
        use crate::suggest;
        let (text, usage) = self.structured(
            suggest::SUGGEST_SYSTEM,
            suggest::suggest_message(req),
            suggest::suggest_schema(),
        )?;
        Ok(suggest::SuggestMade {
            draft: suggest::parse_suggest(&text)?,
            usage,
        })
    }

    fn beside(
        &mut self,
        req: &crate::beside::BesideRequest,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<(String, Usage), BrainError> {
        self.along(
            crate::beside::BESIDE_SYSTEM,
            crate::beside::beside_message(req),
            on_text,
        )
    }

    fn manage(
        &mut self,
        req: &crate::manage::ManageRequest,
    ) -> Result<crate::manage::ManageMade, BrainError> {
        use crate::manage;
        let (text, usage) = self.structured(
            manage::MANAGE_SYSTEM,
            manage::manage_message(req),
            manage::manage_schema(),
        )?;
        Ok(manage::ManageMade {
            draft: manage::parse_manage(&text)?,
            usage,
        })
    }

    fn ask(&mut self, req: &AskRequest) -> Result<Reply, BrainError> {
        self.call(wire::ask_message(req))
    }
}

fn read(message: &Message) -> Result<Reply, BrainError> {
    match message.stop_reason {
        Some(StopReason::Refusal) => return Err(BrainError::Refused),
        Some(StopReason::MaxTokens) => {
            return Err(BrainError::Malformed(
                "답이 길이 한도에서 잘렸습니다".into(),
            ));
        }
        _ => {}
    }
    let items = wire::parse_items(&message.text())?;
    Ok(Reply {
        items,
        usage: usage(message),
    })
}

fn usage(message: &Message) -> Usage {
    let u = &message.usage;
    let n = |v: i64| u64::try_from(v).unwrap_or(0);
    Usage {
        input: n(u.input_tokens),
        output: n(u.output_tokens),
        cache_read: u.cache_read_input_tokens.map(n).unwrap_or(0),
        searches: u
            .server_tool_use
            .as_ref()
            .map(|s| n(s.web_search_requests))
            .unwrap_or(0),
        helper: 0,
    }
}

/// SDK 오류를 두뇌 오류로. 메시지에 키가 섞여 나가지 않도록 SDK 오류 글은 종류만 남긴다
/// 키체인 키 → 환경. 오류 문구에 키는 들어가지 않는다
pub fn client(store: &dyn KeyStore) -> Result<Client, BrainError> {
    // 키체인에 없거나 키체인을 쓸 수 없으면(키체인 서비스가 없는 Linux 등) SDK가 찾는 곳
    // (환경 변수, `ant auth login` 프로필)을 쓴다. 여백은 그 값을 읽지 않는다
    let built = match store.get("anthropic") {
        Ok(Some(k)) => Client::builder().api_key(k.expose()).build(),
        Ok(None) | Err(_) => Client::from_env(),
    };
    built.map_err(|e| {
        BrainError::Unavailable(format!(
            "API 클라이언트를 만들지 못했습니다 ({})",
            kind_name(&e)
        ))
    })
}

/// 새 키로 한 번 확인한다. 저장하기 전에 부른다
pub fn check_key(key: &Secret) -> Result<(), BrainError> {
    let client = Client::builder()
        .api_key(key.expose())
        .max_retries(0)
        .build()
        .map_err(|_| BrainError::Unavailable("키를 HTTP 머리에 넣을 수 없습니다".into()))?;
    AnthropicBrain::with_client(client, "")?.check()
}

fn map_error(e: CallError) -> BrainError {
    match e {
        CallError::Api(api) => match api.kind() {
            ApiErrorKind::Authentication | ApiErrorKind::PermissionDenied => {
                BrainError::Unauthorized
            }
            ApiErrorKind::RateLimit => BrainError::RateLimited,
            kind => BrainError::Unavailable(format!("API 오류 {kind:?} ({})", api.status())),
        },
        // 키체인에도, SDK가 찾는 곳에도 없다. 보내지 않고 실패한다
        CallError::Request(RequestError::MissingCredentials { .. }) => keys::missing("Anthropic"),
        CallError::Timeout(_) => BrainError::Unavailable("시간 초과".into()),
        CallError::Connection(_) => BrainError::Unavailable("연결 실패".into()),
        other => BrainError::Unavailable(format!("API 오류 {}", kind_name(&other))),
    }
}

/// 흘려 받다가 끊겼다
fn cut_off(e: StreamError) -> BrainError {
    match e {
        StreamError::Timeout(_) => BrainError::Unavailable("시간 초과".into()),
        StreamError::Connection(_) => BrainError::Unavailable("연결 실패".into()),
        other => BrainError::Unavailable(format!("API 오류 {}", kind_name(&other))),
    }
}

/// 오류의 종류 이름만(`Decode(..)` → `Decode`). SDK 오류 글에는 응답 머리 등이 섞일 수 있다
fn kind_name(e: &impl std::fmt::Debug) -> String {
    format!("{e:?}")
        .chars()
        .take_while(|c| c.is_alphanumeric())
        .collect()
}

#[cfg(test)]
mod tests {
    //! 가짜 서버에 녹화한 응답을 돌려받아, 요청 모양과 답 읽기를 네트워크 없이 시험한다

    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::thread;

    use serde_json::{Value, json};
    use yeobaek_core::guard::ItemKind;

    use super::*;
    use crate::MakeRequest;

    /// 요청 하나를 받아 `status`와 `body`로 답하고, 받은 요청 본문을 돌려준다
    fn serve_once(status: u16, body: Value) -> (String, thread::JoinHandle<Value>) {
        let (url, h) = serve_seq(vec![(status, body)]);
        (url, thread::spawn(move || h.join().unwrap().remove(0)))
    }

    /// 요청을 차례로 받아 차례대로 답하고, 받은 요청 본문들을 돌려준다
    fn serve_seq(replies: Vec<(u16, Value)>) -> (String, thread::JoinHandle<Vec<Value>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let handle = thread::spawn(move || {
            replies
                .into_iter()
                .map(|(status, body)| answer(&listener, status, body))
                .collect()
        });
        (url, handle)
    }

    fn answer(listener: &TcpListener, status: u16, body: Value) -> Value {
        answer_as(listener, status, "application/json", &body.to_string())
    }

    fn answer_as(listener: &TcpListener, status: u16, kind: &str, body: &str) -> Value {
        {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream);
            let mut len = 0usize;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" {
                    break;
                }
                let lower = line.to_ascii_lowercase();
                if let Some(v) = lower.strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap();
                }
            }
            let mut req = vec![0; len];
            reader.read_exact(&mut req).unwrap();
            let resp = format!(
                "HTTP/1.1 {status} X\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            reader.get_mut().write_all(resp.as_bytes()).unwrap();
            // GET(모델 목록)은 본문이 없다
            if req.is_empty() {
                Value::Null
            } else {
                serde_json::from_slice(&req).unwrap()
            }
        }
    }

    /// 키 확인은 모델 목록 한 쪽만 본다(토큰을 쓰지 않는다). 401이면 인증 실패로 알린다
    #[test]
    fn check_reads_models_and_maps_unauthorized() {
        let page = json!({ "data": [], "has_more": false, "first_id": null, "last_id": null });
        let (url, h) = serve_once(200, page);
        brain(&url).check().unwrap();
        assert_eq!(h.join().unwrap(), Value::Null, "본문 없는 GET");
        let (url, _h) = serve_once(
            401,
            json!({ "type": "error", "error": { "type": "authentication_error", "message": "invalid x-api-key" } }),
        );
        assert_eq!(brain(&url).check().unwrap_err(), BrainError::Unauthorized);
        let (url, _h) = serve_once(
            403,
            json!({ "type": "error", "error": { "type": "permission_error", "message": "no" } }),
        );
        assert!(
            matches!(brain(&url).check().unwrap_err(), BrainError::Unavailable(_)),
            "403은 키 탓이 아니다"
        );
    }

    /// 키가 어디에도 없으면 무엇을 할지 말한다("API 오류 Request"가 아니라)
    #[test]
    fn missing_key_says_what_to_do() {
        let client = Client::builder()
            .base_url("http://127.0.0.1:9")
            .max_retries(0)
            .build()
            .unwrap();
        let e = AnthropicBrain::with_client(client, "claude-opus-5-5")
            .unwrap()
            .check()
            .unwrap_err();
        assert!(matches!(e, BrainError::Blocked(_)), "{e:?}");
        let e = e.to_string();
        assert!(e.contains("Anthropic API 키가 없습니다"), "{e}");
        assert!(e.contains("Claude Code"), "{e}");
        // 다른 회사도 같은 말로
        let none = crate::keys::MemoryKeys::default();
        for e in [
            crate::openai::OpenAi::connect("m", &none).err().unwrap(),
            crate::google::Google::connect("m", &none).err().unwrap(),
        ] {
            assert!(matches!(e, BrainError::Blocked(_)), "{e:?}");
        }
    }

    fn brain(url: &str) -> AnthropicBrain {
        let client = Client::builder()
            .api_key("test-key")
            .base_url(url)
            .max_retries(0)
            .build()
            .unwrap();
        AnthropicBrain::with_client(client, "claude-opus-5-5").unwrap()
    }

    fn message(text: &str, stop: &str) -> Value {
        json!({
            "id": "msg_test",
            "type": "message",
            "role": "assistant",
            "model": "claude-opus-5-5",
            "content": [{ "type": "text", "text": text }],
            "stop_reason": stop,
            "stop_sequence": null,
            "usage": {
                "input_tokens": 1200,
                "output_tokens": 80,
                "cache_read_input_tokens": 1000,
                "server_tool_use": { "web_search_requests": 0, "web_fetch_requests": 0 }
            }
        })
    }

    #[test]
    fn sends_schema_and_reads_items_and_usage() {
        let text =
            r#"{"items":[{"kind":"counter","text":"학습 데이터 길이 분포로도 설명됩니다."}]}"#;
        let (url, server) = serve_once(200, message(text, "end_turn"));
        let req = AskRequest {
            question: "반론이 있을까?".into(),
            purpose: "읽을 사람: 심사위원".into(),
            ..Default::default()
        };
        let reply = brain(&url).ask(&req).unwrap();
        let sent = server.join().unwrap();

        assert_eq!(reply.items[0].kind, ItemKind::Counter);
        assert_eq!(reply.usage.input, 1200);
        assert_eq!(reply.usage.cache_read, 1000);

        assert_eq!(sent["model"], "claude-opus-5-5");
        assert_eq!(sent["output_config"]["format"]["type"], "json_schema");
        assert_eq!(sent["output_config"]["effort"], "medium");
        assert!(sent.get("fallbacks").is_none(), "다른 모델로 넘기지 않는다");
        let user = sent["messages"][0]["content"].to_string();
        assert!(user.contains("<purpose>") && user.contains("<question>"));
    }

    /// 맥락 없이 읽기는 본문만 보내고 검색하지 않는다
    #[test]
    fn reading_sends_only_the_draft() {
        let text = r#"{"reader":"연구자","after":"원인을 안다","gist":"위치가 원인이다","question":"","contribution":"","feeling":"","claims":[]}"#;
        let (url, server) = serve_once(200, message(text, "end_turn"));
        let req = crate::reading::ReadRequest {
            draft: "본문 한 줄".into(),
        };
        let got = brain(&url).read(&req).unwrap();
        let sent = server.join().unwrap();
        assert_eq!(got.draft.reader, "연구자");
        assert!(sent["system"].to_string().contains("처음 보는 독자"));
        assert!(sent.get("tools").is_none(), "읽기는 검색하지 않는다");
        assert_eq!(
            sent["messages"][0]["content"],
            json!("<draft>\n본문 한 줄\n</draft>")
        );
    }

    /// 쓸거리 추천: 도구 없이 번호 붙인 재료만
    #[test]
    fn suggesting_sends_numbered_materials_without_tools() {
        use crate::suggest::{suggest, tests::request};
        let text = r#"{"items":[{"what":"그늘과 기온 측정값","why":"원인을 짐작으로만 적었다","basis":[4],"after":3,"text":"그늘 아래는 2.3도 낮았다[4]."}]}"#;
        let (url, server) = serve_once(200, message(text, "end_turn"));
        let got = suggest(&mut brain(&url), &request(), &Default::default()).unwrap();
        let sent = server.join().unwrap();
        assert_eq!(got.items.len(), 1, "{:?}", got.dropped);
        assert!(
            got.items[0]
                .text
                .starts_with("그늘 아래는 2.3도 낮았다[1].")
        );
        assert!(got.usage.output > 0);
        assert!(sent.get("tools").is_none());
        let message = sent["messages"][0].to_string();
        assert!(message.contains("[4] (모은 자료)"));
        assert!(
            !message.contains("https://forest.example"),
            "주소는 보내지 않는다"
        );
    }

    /// 같이 쓰기: 흘려 받는다. 스키마와 도구는 없다. 쓴 양은 끝에 온 것까지 센다
    #[test]
    fn writing_beside_streams_the_text() {
        use crate::beside::{BesideRequest, beside};
        let start = {
            let mut m = message("", "end_turn");
            m["content"] = json!([]);
            m["stop_reason"] = Value::Null;
            m
        };
        let text = |t: &str| json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": t}});
        let events = [
            json!({"type": "message_start", "message": start}),
            json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
            text("담장 밑은 "),
            text("한낮에도 서늘했다."),
            json!({"type": "content_block_stop", "index": 0}),
            json!({"type": "message_delta", "delta": {"stop_reason": "end_turn", "stop_sequence": null}, "usage": {"output_tokens": 33}}),
            json!({"type": "message_stop"}),
        ];
        let body: String = events
            .iter()
            .map(|e| format!("event: {}\ndata: {e}\n\n", e["type"].as_str().unwrap()))
            .collect();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = thread::spawn(move || answer_as(&listener, 200, "text/event-stream", &body));
        let req = BesideRequest {
            base: crate::suggest::tests::request(),
            chars: 150,
            ..Default::default()
        };
        let mut live: Vec<String> = Vec::new();
        let got = beside(&mut brain(&url), &req, &Default::default(), &mut |t| {
            live.push(t.into())
        })
        .unwrap();
        let sent = server.join().unwrap();
        assert_eq!(live, ["담장 밑은 ", "담장 밑은 한낮에도 서늘했다."]);
        assert_eq!(got.text, "담장 밑은 한낮에도 서늘했다.");
        assert_eq!(got.usage.output, 33);
        assert_eq!(sent["stream"], true);
        assert!(sent.get("tools").is_none());
        assert!(sent["output_config"].get("format").is_none());
    }

    /// 자료원 관리: 도구 없이, 목록과 말만. 답은 제안으로 온다
    #[test]
    fn managing_sources_sends_words_and_the_list_without_tools() {
        use crate::manage::{Action, ManageRequest, manage, tests::known};
        let text = r#"{"changes":[{"action":"off","source":"arxiv","value":0,"address":0,"name":""}],"note":""}"#;
        let (url, server) = serve_once(200, message(text, "end_turn"));
        let req = ManageRequest::new("arXiv 꺼 줘", known()).unwrap();
        let got = manage(&mut brain(&url), &req).unwrap();
        let sent = server.join().unwrap();
        assert_eq!(got.changes[0].action, Action::Off);
        assert!(got.usage.output > 0);
        assert!(sent.get("tools").is_none());
        assert!(sent["system"].to_string().contains("제안만 한다"));
        assert!(sent["messages"][0].to_string().contains("arXiv 꺼 줘"));
    }

    #[test]
    fn review_sends_claims_with_review_schema() {
        let text = r#"{"critiques":[{"claim":1,"holds":false,"points":[{"kind":"alternative","text":"문서 길이 분포로도 설명됩니다."}],"conditions":["위치만 바꾼 실험에서도 차이가 나야 합니다."]}]}"#;
        let (url, server) = serve_once(200, message(text, "end_turn"));
        let req = ReviewRequest {
            claims: vec!["모델은 가운데 정보를 놓친다.".into()],
            ..Default::default()
        };
        let got = brain(&url).review(&req).unwrap();
        let sent = server.join().unwrap();
        assert!(!got.critiques[0].holds);
        assert_eq!(got.usage.output, 80);
        assert!(sent["system"].to_string().contains("틀렸다고 가정"));
        let schema = sent["output_config"]["format"]["schema"].to_string();
        assert!(schema.contains("hidden_premise"), "{schema}");
        assert!(sent.get("tools").is_none(), "검토는 검색하지 않는다");
        assert!(
            sent["messages"][0]["content"]
                .to_string()
                .contains("1. 모델은")
        );
    }

    #[test]
    fn block_sends_evidence_with_block_schema() {
        let text = r#"{"ok":true,"why":"","title":"t","columns":["a","b"],"rows":[["x","75.8"]],"row_sources":[1],"chart":{"type":"bar","x":0,"y":[1],"log":false},"quote":null}"#;
        let (url, server) = serve_once(200, message(text, "end_turn"));
        let req = crate::block::BlockRequest {
            instruction: "막대로".into(),
            evidence: vec![crate::block::Evidence {
                title: "자료".into(),
                locator: "https://example.org".into(),
                text: "정확도 75.8%".into(),
            }],
            ..Default::default()
        };
        let got = brain(&url).block(&req).unwrap();
        let sent = server.join().unwrap();
        assert_eq!(got.draft.rows, [["x", "75.8"]]);
        assert!(sent["system"].to_string().contains("evidence에 있는 것만"));
        let schema = sent["output_config"]["format"]["schema"].to_string();
        assert!(schema.contains("row_sources"), "{schema}");
        assert!(sent.get("tools").is_none(), "블록은 검색하지 않는다");
        assert!(
            sent["messages"][0]["content"]
                .to_string()
                .contains("[1] 자료 <https://example.org>")
        );
    }

    #[test]
    fn make_sends_writer_prompt_without_schema_and_reads_text() {
        let (url, server) = serve_once(
            200,
            message("위치 인코딩이 먼 위치의 신호를 약하게 만든다.", "end_turn"),
        );
        let req = MakeRequest {
            instruction: "한 문장으로".into(),
            target: Some("고칠 글".into()),
            ..Default::default()
        };
        let made = brain(&url).make(&req).unwrap();
        let sent = server.join().unwrap();
        assert_eq!(made.text, "위치 인코딩이 먼 위치의 신호를 약하게 만든다.");
        assert_eq!(made.usage.input, 1200);
        assert!(
            sent["output_config"].get("format").is_none(),
            "글을 받으므로 형식을 강제하지 않는다"
        );
        assert!(sent["system"].to_string().contains("써줘"));
        assert!(sent.get("fallbacks").is_none());
        let user = sent["messages"][0]["content"].to_string();
        assert!(user.contains("<target>") && user.contains("<instruction>"));
    }

    #[test]
    fn make_refusal_is_reported() {
        let (url, server) = serve_once(200, message("", "refusal"));
        let req = MakeRequest {
            instruction: "써줘".into(),
            ..Default::default()
        };
        assert!(matches!(brain(&url).make(&req), Err(BrainError::Refused)));
        server.join().unwrap();
    }

    #[test]
    fn prose_answer_is_dropped() {
        let (url, server) = serve_once(200, message("이렇게 고쳐 쓰면 됩니다: ...", "end_turn"));
        let e = brain(&url).ask(&AskRequest::default()).unwrap_err();
        server.join().unwrap();
        assert!(matches!(e, BrainError::Malformed(_)));
    }

    #[test]
    fn refusal_is_reported_not_rerouted() {
        let (url, server) = serve_once(200, message("", "refusal"));
        let mut b = brain(&url);
        let e = b.ask(&AskRequest::default()).unwrap_err();
        server.join().unwrap();
        assert_eq!(e, BrainError::Refused);
        // 버린 답에 든 양도 센다
        assert_eq!(b.spent().input, 1200);
    }

    #[test]
    fn status_401_means_reconnect() {
        let err = json!({
            "type": "error",
            "error": { "type": "authentication_error", "message": "invalid x-api-key" }
        });
        let (url, server) = serve_once(401, err);
        let e = brain(&url).ask(&AskRequest::default()).unwrap_err();
        server.join().unwrap();
        assert_eq!(e, BrainError::Unauthorized);
    }

    fn search_hit(id: &str, url: &str) -> [Value; 2] {
        [
            json!({ "type": "server_tool_use", "id": id, "name": "web_search",
                    "input": { "query": "lost in the middle" } }),
            json!({ "type": "web_search_tool_result", "tool_use_id": id,
                    "content": [{ "type": "web_search_result", "url": url, "title": "논문",
                                  "encrypted_content": "enc", "page_age": null }] }),
        ]
    }

    fn turn(content: Vec<Value>, stop: &str, container: Option<&str>) -> Value {
        let mut m = message("", stop);
        m["content"] = Value::Array(content);
        m["usage"]["server_tool_use"]["web_search_requests"] = json!(1);
        if let Some(id) = container {
            m["container"] =
                json!({ "id": id, "expires_at": "2026-12-19T00:00:00Z", "skills": null });
        }
        m
    }

    /// 찾아 쓰기: 웹 검색을 켜고 JSON(글 + 출처)을 읽는다. 검색 결과 주소를 모은다
    #[test]
    fn research_make_searches_and_reads_text_with_sources() {
        let written = r#"{"text":"가운데 정보가 덜 쓰인다[1].","sources":[{"title":"논문","url":"https://a.example/1","quote":"원문 구절"}]}"#;
        let mut content = search_hit("srvtoolu_1", "https://a.example/1").to_vec();
        content.push(json!({ "type": "text", "text": written }));
        let (url, server) = serve_seq(vec![(200, turn(content, "end_turn", None))]);
        let req = MakeRequest {
            instruction: "근거 붙여서".into(),
            research: true,
            ..Default::default()
        };
        let made = brain(&url).make(&req).unwrap();
        let sent = server.join().unwrap();
        assert_eq!(made.text, "가운데 정보가 덜 쓰인다[1].");
        assert_eq!(made.sources[0].url, "https://a.example/1");
        assert_eq!(made.seen, ["https://a.example/1"]);
        assert_eq!(made.usage.searches, 1);
        assert_eq!(sent[0]["tools"][0]["type"], "web_search_20260318");
        assert!(sent[0]["system"].to_string().contains("찾아 쓰기"));
        assert!(sent[0]["output_config"].get("format").is_none());
    }

    /// 그냥 쓰기에는 검색 도구를 붙이지 않는다
    #[test]
    fn plain_make_has_no_search_tool() {
        let (url, server) = serve_once(200, message("글", "end_turn"));
        let req = MakeRequest {
            instruction: "써".into(),
            ..Default::default()
        };
        brain(&url).make(&req).unwrap();
        assert!(server.join().unwrap().get("tools").is_none());
    }

    /// 차면 보내기: 웹 검색을 켜고, pause_turn이면 답을 그대로 붙여 이어 보내고, 검색 결과의 주소를 모은다
    #[test]
    fn collect_searches_resumes_pause_and_reads_final_json() {
        let cards = r#"{"cards":[{"kind":"evidence","about":"가운데 정보","summary":"요약",
            "sources":[{"title":"논문","url":"https://b.example/2","quote":"원문 구절"}]}]}"#;
        let first = turn(
            search_hit("srvtoolu_1", "https://a.example/1").to_vec(),
            "pause_turn",
            Some("container_1"),
        );
        let mut content = vec![json!({ "type": "text", "text": "더 찾아보겠습니다. {" })];
        content.extend(search_hit("srvtoolu_2", "https://b.example/2"));
        content.push(json!({ "type": "text", "text": cards }));
        let second = turn(content, "end_turn", None);
        let (url, server) = serve_seq(vec![(200, first), (200, second)]);

        let got = brain(&url).collect(&CollectPacket::default()).unwrap();
        let sent = server.join().unwrap();

        assert_eq!(got.cards.len(), 1);
        assert_eq!(got.cards[0].sources[0].url, "https://b.example/2");
        assert_eq!(got.seen, ["https://a.example/1", "https://b.example/2"]);
        assert_eq!(got.usage.input, 2400);
        assert_eq!(got.usage.searches, 2);

        assert_eq!(sent[0]["tools"][0]["type"], "web_search_20260318");
        assert!(
            sent[0]["output_config"].get("format").is_none(),
            "인용과 구조화 출력은 함께 쓸 수 없다"
        );
        // 이어 보낼 때: 받은 답을 그대로 붙이고, 같은 실행 칸을 쓰고, 글을 더하지 않는다
        let msgs = sent[1]["messages"].as_array().unwrap();
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[1]["role"], "assistant");
        assert_eq!(msgs[1]["content"][1]["type"], "web_search_tool_result");
        assert_eq!(sent[1]["container"], "container_1");
    }

    /// 가짜 색인: 검색어를 기억하고 논문 하나를 돌려준다
    struct FakeIndex(std::sync::Mutex<Vec<String>>);

    impl Scholar for FakeIndex {
        fn lookup(&self, _: &scholar::PaperId) -> Result<Option<Paper>, String> {
            Ok(None)
        }
        fn search(&self, query: &str, _n: usize) -> Result<Vec<Paper>, String> {
            self.0.lock().unwrap().push(query.into());
            Ok(vec![Paper {
                id: scholar::PaperId::Arxiv("2307.03172".into()),
                title: "Lost in the Middle".into(),
                year: Some(2023),
                venue: Some("TACL".into()),
                authors: vec!["Liu".into()],
                abstract_text:
                    "performance is often highest when relevant information occurs at the beginning"
                        .into(),
                retracted: None,
            }])
        }
    }

    /// 학술 검색: 두뇌가 search_papers를 부르면(tool_use) 이 컴퓨터에서 색인을 찾아 tool_result로 돌려주고 이어 보낸다.
    /// 찾은 논문 주소는 seen에 들어간다(지어낸 주소와 구별). 사용자의 글은 색인으로 가지 않는다(검색어만)
    #[test]
    fn collect_answers_paper_searches_and_marks_papers_seen() {
        let ask = turn(
            vec![
                json!({ "type": "tool_use", "id": "toolu_1", "name": "search_papers",
                         "input": { "query": "lost in the middle long context" } }),
            ],
            "tool_use",
            None,
        );
        let cards = r#"{"cards":[{"kind":"evidence","about":"가운데","summary":"요약",
            "sources":[{"title":"x","url":"https://arxiv.org/abs/2307.03172","quote":"q"}]}]}"#;
        let done = turn(
            vec![json!({ "type": "text", "text": cards })],
            "end_turn",
            None,
        );
        let (url, server) = serve_seq(vec![(200, ask), (200, done)]);
        let index = Arc::new(FakeIndex(Default::default()));
        let got = brain(&url)
            .with_scholar(index.clone())
            .collect(&CollectPacket {
                recent: vec!["비밀스러운 초안 문단".into()],
                ..Default::default()
            })
            .unwrap();
        let sent = server.join().unwrap();

        assert_eq!(
            *index.0.lock().unwrap(),
            ["lost in the middle long context"]
        );
        assert_eq!(got.seen, ["https://arxiv.org/abs/2307.03172"]);
        assert_eq!(got.papers.len(), 1);
        // 도구: 학술 검색이 먼저, 웹 검색
        assert_eq!(sent[0]["tools"][0]["name"], "search_papers");
        assert_eq!(sent[0]["tools"][1]["type"], "web_search_20260318");
        // 이어 보낼 때: 받은 답(assistant) + 도구 결과(user)
        let msgs = sent[1]["messages"].as_array().unwrap();
        assert_eq!(msgs.len(), 3);
        assert_eq!(msgs[1]["role"], "assistant");
        let result = &msgs[2]["content"][0];
        assert_eq!(result["type"], "tool_result");
        assert_eq!(result["tool_use_id"], "toolu_1");
        let papers: Value = serde_json::from_str(result["content"].as_str().unwrap()).unwrap();
        assert_eq!(
            papers["papers"][0]["url"],
            "https://arxiv.org/abs/2307.03172"
        );
        assert_eq!(papers["papers"][0]["year"], 2023);
    }

    struct FakeFinder;

    impl Finder for FakeFinder {
        fn places(&self) -> Vec<Spot> {
            vec![Spot {
                name: "books".into(),
                about: "책".into(),
            }]
        }
        fn statistics_ready(&self) -> bool {
            true
        }
        fn search(&self, _: &str, _: &str) -> Result<Vec<Entry>, String> {
            Err("꺼 둔 자료 찾는 곳입니다".into())
        }
        fn statistics(&self, indicator: &str, country: &str) -> Result<Vec<Entry>, String> {
            assert_eq!((indicator, country), ("SP.POP.TOTL", "KOR"));
            Ok(vec![reference::tests::population()])
        }
    }

    /// 백과·책·통계 도구: 켜진 곳만 고르게 주고, 찾은 기록은 확인까지 이어진다(통계 한 줄을 옮긴 카드가 남는다)
    #[test]
    fn collect_uses_statistics_and_checks_them() {
        let call = |id: &str, name: &str, input: Value| json!({ "type": "tool_use", "id": id, "name": name, "input": input });
        let ask = turn(
            vec![
                call(
                    "t1",
                    "get_statistics",
                    json!({ "indicator": "SP.POP.TOTL", "country": "KOR" }),
                ),
                call(
                    "t2",
                    "search_references",
                    json!({ "where": "books", "query": "q" }),
                ),
                call(
                    "t3",
                    "search_references",
                    json!({ "where": "어딘가", "query": "q" }),
                ),
            ],
            "tool_use",
            None,
        );
        let url = "https://data.worldbank.org/indicator/SP.POP.TOTL?locations=KR";
        let card = |summary: &str, quote: &str| {
            json!({ "kind": "evidence", "about": "인구", "summary": summary,
            "sources": [{ "title": "x", "url": url, "quote": quote }] })
        };
        let cards = json!({ "cards": [
            card("2023년 인구는 51,712,619명", "Korea, Rep., Population, total, 2023: 51712619"),
            card("인구가 많다", "Korea, Rep., Population, total, 2020: 51712619"),
        ] });
        let done = turn(
            vec![json!({ "type": "text", "text": cards.to_string() })],
            "end_turn",
            None,
        );
        let (base, server) = serve_seq(vec![(200, ask), (200, done)]);
        let mut b = brain(&base).with_finder(Arc::new(FakeFinder));
        let check = scholar::Checker::standard(false).unwrap();
        let got = crate::collect(
            &mut b,
            &CollectPacket::default(),
            "",
            &Default::default(),
            &check,
        )
        .unwrap();
        let sent = server.join().unwrap();
        assert_eq!(sent[0]["tools"][0]["name"], "search_references");
        assert_eq!(
            sent[0]["tools"][0]["input_schema"]["properties"]["where"]["enum"],
            json!(["books"])
        );
        assert_eq!(sent[0]["tools"][1]["name"], "get_statistics");
        let results = &sent[1]["messages"][2]["content"];
        assert!(results[0]["is_error"].is_null());
        assert_eq!(results[1]["is_error"], true);
        assert_eq!(results[2]["is_error"], true);
        assert_eq!((got.kept.len(), got.dropped.len()), (1, 1), "{got:?}");
        assert!(got.kept[0].sources[0].title.starts_with("The World Bank"));
    }

    /// 학술 검색 한도를 넘으면 오류 결과로 답한다(색인을 더 찾지 않는다)
    #[test]
    fn paper_searches_are_limited() {
        let ask = turn(
            vec![
                json!({ "type": "tool_use", "id": "toolu_x", "name": "search_papers",
                         "input": { "query": "q" } }),
            ],
            "tool_use",
            None,
        );
        let done = turn(
            vec![json!({ "type": "text", "text": "{\"cards\":[]}" })],
            "end_turn",
            None,
        );
        let mut replies: Vec<(u16, Value)> = (0..=MAX_PAPER_SEARCHES)
            .map(|_| (200, ask.clone()))
            .collect();
        replies.push((200, done));
        let (url, server) = serve_seq(replies);
        let index = Arc::new(FakeIndex(Default::default()));
        let got = brain(&url)
            .with_scholar(index.clone())
            .collect(&CollectPacket::default());
        let sent = server.join().unwrap();
        assert!(got.unwrap().cards.is_empty());
        assert_eq!(index.0.lock().unwrap().len(), MAX_PAPER_SEARCHES);
        let last = sent.last().unwrap()["messages"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()
            .clone();
        assert_eq!(last["content"][0]["is_error"], true);
    }

    /// 색인이 없으면(시험 기본) 학술 검색 도구를 주지 않는다
    #[test]
    fn no_paper_tool_without_an_index() {
        let done = turn(
            vec![json!({ "type": "text", "text": "{\"cards\":[]}" })],
            "end_turn",
            None,
        );
        let (url, server) = serve_seq(vec![(200, done)]);
        brain(&url).collect(&CollectPacket::default()).unwrap();
        let sent = server.join().unwrap();
        assert_eq!(sent[0]["tools"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn collect_gives_up_after_too_many_pauses() {
        let pause = turn(vec![], "pause_turn", None);
        let replies = (0..=MAX_RESUMES).map(|_| (200, pause.clone())).collect();
        let (url, server) = serve_seq(replies);
        let e = brain(&url).collect(&CollectPacket::default()).unwrap_err();
        server.join().unwrap();
        assert!(matches!(e, BrainError::Malformed(_)));
    }
}
