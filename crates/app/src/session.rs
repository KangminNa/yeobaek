//! 열린 글 하나. 편집을 받아 기록하고, 신호를 모으고, 저장한다. 목적 파일도 여기서 읽고 쓴다.
//! 차면 보내기의 묶음을 만들고([`Session::take_collect`]), 돌아온 카드를 쌓는다([`Session::add_gathered`]).
//! 두뇌를 부르는 일은 하지 않는다(앱이 잠금 밖의 스레드에서 한다).
//! 작성 출처(내부용)를 편집마다 옮기고, 저장할 때 남긴다. 신호와 초점은 사람이 쓴 구간에서만 나온다.
//! Tauri를 모르는 코드라서 창 없이 시험한다. 시계는 인자([`Clock`])로 받는다.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{Value, json};
use yeobaek_brain::proxy::Routed;
use yeobaek_brain::{BrainError, CollectPacket, DropKind, Gathered, Usage};
use yeobaek_core::card::{Card, CardKind, CardStatus, Source};
use yeobaek_core::claim::Mark;
use yeobaek_core::edit::{Edit, Tracker, Via, sentence_at};
use yeobaek_core::keyword;
use yeobaek_core::now::{self, Now};
use yeobaek_core::provenance::{Insert, Origin, Provenance, Span};
use yeobaek_core::purpose::{self, Purpose, PurposeKind};
use yeobaek_core::signal::{Signal, Weights};
use yeobaek_core::text::{char_len, paragraphs};
use yeobaek_core::trigger::{self, Decision, TriggerConfig, TriggerState};
use yeobaek_library::decode;
use yeobaek_store::{CardRow, SpanRow, Store, UsageRow, kind};

use crate::place;
use crate::suggest::FULL_CHARS;

/// 멈출 때마다 "새 키워드" 신호는 이만큼까지만 낸다. 붙여 넣은 글 하나로 무게가 넘치지 않게
pub const MAX_NEW_KEYWORDS: usize = 3;
/// 묶음에 넣는 최근 문단 수
pub const RECENT_PARAGRAPHS: usize = 3;
/// 글을 열 때 기록에서 읽는 신호 수(망설인 흔적을 찾으려고)
pub const MAX_MARKS: usize = 1_000;

/// 화면에 돌려주는 상태. 패널(5단계)이 이것을 그린다
/// 옛 판을 남기는 사이
const KEEP_EVERY_MS: u64 = 10 * 60 * 1000;
/// 한 번에 이보다 많이 줄어들면(글자 수) 때가 안 되었어도 옛 판을 남긴다
const KEEP_SHRINK: usize = 200;

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Status {
    /// 지난 호출 뒤 쌓인 신호 무게
    pub weight: f32,
    /// 이번에 나온 신호 수
    pub signals: usize,
    /// 편집기와 사본이 어긋났다. 화면은 본문 전체로 `resync`를 불러야 한다
    pub out_of_sync: bool,
    /// 저장은 했지만 알릴 것이 있다(밖에서 고친 글을 옛 판으로 남김, 기록 실패)
    pub notice: Option<String>,
    /// 패널 "지금". 입력이 멈췄을 때만 채운다(타이핑 중에는 패널을 바꾸지 않는다)
    pub now: Option<Now>,
    /// 모은 카드. "지금"과 같이 멈췄을 때만 채운다
    pub cards: Option<Vec<Card>>,
    /// 검토 보기. 켰을 때, 멈췄을 때만 채운다
    pub review: Option<crate::review::ReviewView>,
    /// 미리 찾아 둔 자료(예측과 접어 둔 자료). 멈췄을 때만 채운다
    pub predictions: Option<crate::predict::PredictView>,
}

/// 차면 보내기 한 번에 두뇌로 갈 것과, 돌아왔을 때 쓸 것
/// 수집 한 번의 결과: 쌓은 카드 수와 버린 카드의 까닭
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GatherCount {
    pub added: usize,
    pub dropped: Vec<(DropKind, usize)>,
}

#[derive(Debug, Clone)]
pub struct Pending {
    /// 어느 글의 묶음인가. 돌아왔을 때 다른 글이 열려 있으면 버린다
    pub path: PathBuf,
    pub packet: CollectPacket,
    /// 차단 함수 비교용 초안 전체. 두뇌로 가지 않는다
    pub draft: String,
    /// 호출 기준(결정과 그 근거). 카드의 `trigger_reason`에도 남는다
    pub reason: Value,
    /// 카드를 만든 계기 문단
    pub anchor: String,
}

/// 지금 시각과 오늘이 시작된 시각(사용자 시간대). 화면 쪽(state.rs의 `clock`)이 정해서 넘긴다
#[derive(Debug, Clone, Copy)]
pub struct Clock {
    pub now_ms: u64,
    pub day_start_ms: u64,
}

/// 목적 화면에 보여줄 것
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PurposeView {
    pub kind: PurposeKind,
    /// 양식의 모든 칸(빈칸 포함) + 양식 밖에 채운 칸, (이름, 값)
    pub fields: Vec<(String, String)>,
    /// 0이면 아직 목적 파일이 없다
    pub version: i64,
    /// 종류별 칸 이름. 화면에서 논문 ↔ 글을 바꿀 때 쓴다
    pub layouts: Layouts,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Layouts {
    pub paper: Vec<&'static str>,
    pub essay: Vec<&'static str>,
}

pub struct Session {
    path: PathBuf,
    pub(crate) store: Store,
    pub(crate) tracker: Tracker,
    trigger: TriggerState,
    trigger_cfg: TriggerConfig,
    weights: Weights,
    pub(crate) purpose: Purpose,
    out_of_sync: bool,
    /// 이번 세션(sessions 표의 줄)과 시작 시각. 글을 열 때 열고, 다른 글을 열거나 앱을 끌 때 닫는다
    pub(crate) session: Option<(i64, u64)>,
    /// 이미 나온 키워드. 처음 나온 것만 "새 키워드" 신호가 된다
    known: HashSet<String>,
    /// 지난 호출 뒤 신호 종류별 개수. 호출 기준에 함께 남긴다
    since: BTreeMap<&'static str, u32>,
    /// 작성 출처. 본문 사본(`tracker`)과 같이 움직인다
    pub(crate) prov: Provenance,
    /// 이번에 받은 써줘 미리보기, 요청 번호 → 글. 넣을 때 같은 글인지 확인한다(없으면 기록에서 찾는다)
    pub(crate) previews: HashMap<i64, String>,
    /// 지금 맥락에 들어갈 서재 조각. 앱이 색인에서 찾아 넣는다([`crate::library`])
    pub(crate) library: Vec<yeobaek_library::search::Hit>,
    /// 차면 보내기 때가 되었다: 서재에서 모델 없이 찾을 것. 두뇌 한도에 걸려 보내지 않을 때도 채운다
    pub(crate) library_due: Option<crate::library::LibraryAsk>,
    /// 썼다 지운 흔적과 그 자리 문장(지난번 작업 것 포함). 반박할 주장을 고를 때 망설임으로 센다
    pub(crate) marks: Vec<Mark>,
    /// 검토 보기를 켰다. 켰을 때만 반박을 부르고 보여준다
    pub(crate) reviewing: bool,
    /// 마지막으로 검토를 보낸 때
    pub(crate) last_review: Option<u64>,
    /// 멈추면 저절로 쓸거리를 추천한다
    pub(crate) suggesting: bool,
    /// 마지막으로 추천을 부른 때
    pub(crate) last_suggest: Option<u64>,
    /// 같이 쓰기를 켰다
    pub(crate) beside: bool,
    /// 같이 쓰기를 마지막으로 부른 때와, 그때 사람이 쓴 글자 수
    pub(crate) last_beside: Option<(u64, usize)>,
    /// 마지막으로 고친 자리의 끝(UTF-16). 커서를 모를 때 글쓴이가 머무는 곳이다
    pub(crate) last_edit: Option<usize>,
    /// 새로 예측한 주제: 서재에서 찾아 묶을 것. 앱이 가져간다([`Session::take_predicted_due`])
    pub(crate) predicted_due: Vec<crate::library::LibraryAsk>,
    /// 마지막으로 읽거나 저장한 뒤에 받은 편집이 있다
    unsaved: bool,
    /// 화면이 같은 편집을 다시 보낸다(기록하지 못했다고 답했다). 사본에는 이미 들어 있을 수 있다
    resending: bool,
    /// 마지막으로 읽거나 쓴 파일의 지문. 지금 파일과 다르면 앱 밖에서 고친 것이다
    on_disk: Option<blake3::Hash>,
    /// 이번 세션에서 마지막으로 옛 판을 남긴 때
    kept_at: Option<u64>,
}

impl Session {
    /// 글을 열고 화면에 줄 것을 만든다(`view`). 기록 파일이 깨져 실패하면 옆으로 옮기고 새 기록으로 다시 연다:
    /// 기록이 깨졌다고 멀쩡한 본문까지 못 열면 안 된다. 깨진 기록은 지우지 않고, 옮긴 이름을 돌려준다
    pub fn open_with<T>(
        path: &Path,
        view: impl Fn(&mut Self, String) -> Result<T, String>,
    ) -> Result<(Self, T, Option<String>), String> {
        let once = || {
            let (mut s, text) = Self::open(path)?;
            let v = view(&mut s, text)?;
            Ok((s, v))
        };
        let (e, db) = match (once(), db_path(path)) {
            (Ok((s, v)), _) => return Ok((s, v, None)),
            (Err(e), Ok(db)) if yeobaek_store::is_damaged(&db) => (e, db),
            (Err(e), _) => return Err(e),
        };
        eprintln!("깨진 기록을 옮기고 다시 엽니다: {e}");
        let to = aside_path(&db, now_ms());
        yeobaek_store::rename(&db, &to)
            .map_err(|why| format!("깨진 기록을 옮기지 못했습니다: {}", io_why(&why)))?;
        let (s, v) = once()?;
        let name = to.file_name().unwrap_or_default().to_string_lossy();
        Ok((s, v, Some(name.into_owned())))
    }

    /// 글을 연다. 기록은 글 옆 `.yeobaek/<파일>.db`
    pub fn open(path: &Path) -> Result<(Self, String), String> {
        let why = |e| format!("{} ({})", io_why(&e), path.display());
        let bytes = std::fs::read(path).map_err(why)?;
        let on_disk = blake3::hash(&bytes);
        let raw = decode::text(bytes).map_err(why)?;
        // 편집기는 줄바꿈을 모두 \n 하나로 센다. 사본도 같아야 편집의 자리가 맞는다
        let text = raw.replace("\r\n", "\n").replace('\r', "\n");
        let db = db_path(path)?;
        if let Some(dir) = db.parent() {
            yeobaek_store::make_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let store = Store::open(&db).map_err(|e| format!("기록을 열지 못했습니다: {e}"))?;
        let purpose_raw = decode::read_text(&purpose_path(path)).unwrap_or_default();
        // 앱 밖에서 고친 목적도 버전으로 남긴다
        if !purpose_raw.is_empty() {
            store
                .add_purpose_version(now_ms(), &purpose_raw)
                .map_err(err)?;
        }
        let mut s = Self::with_store(path, store, &text, &purpose_raw);
        s.on_disk = Some(on_disk);
        s.load_provenance(&text)?;
        s.trigger.chars = s.human_chars();
        s.begin_session(now_ms())?;
        // 되살리기를 준비하지 못해도 글은 열린다
        if let Err(e) = s
            .keep_lost(&text, now_ms())
            .and_then(|()| s.mark_base(&text, false, now_ms()))
        {
            // 기록이 깨진 것이면 앞으로 쓰는 것도 남지 않는다. 여는 쪽이 새 기록으로 다시 연다
            if yeobaek_store::is_damaged(&db) {
                return Err(e);
            }
            eprintln!("저장하지 못한 글이 있는지 보지 못했습니다: {e}");
        }
        Ok((s, text))
    }

    /// 세션을 연다. 지난번에 닫지 못한 세션(앱이 갑자기 꺼짐)이 있으면 마지막 기록 시각으로 먼저 닫는다
    pub fn begin_session(&mut self, at_ms: u64) -> Result<(), String> {
        let last = self.store.last_event_at().map_err(err)?;
        for (id, started) in self.store.unfinished_sessions().map_err(err)? {
            let ended = last.unwrap_or(started).max(started);
            self.compact(id, started, ended)?;
        }
        self.session = Some((self.store.start_session(at_ms).map_err(err)?, at_ms));
        Ok(())
    }

    /// 세션을 닫고 압축한다. 다른 글을 열 때와 앱을 끌 때 부른다. 두 번 불러도 한 번만 닫는다
    pub fn end_session(&mut self, at_ms: u64) -> Result<(), String> {
        if let Some((id, started)) = self.session.take() {
            self.compact(id, started, at_ms.max(started))?;
        }
        Ok(())
    }

    /// 이 글을 떠난다(다른 글 열기, 앱 끄기): 화면이 저장하지 못한 편집이 있으면 앱이 든 사본으로 저장하고 세션을 닫는다.
    /// 맥에서 Dock으로 끄면 화면에 물을 틈이 없어 여기가 마지막이다. 저장하지 못해도 떠나는 것은 막지 않는다
    pub fn leave(&mut self, at_ms: u64) -> Result<(), String> {
        if let Err(e) = self.save_own_copy(at_ms) {
            eprintln!("글을 떠나기 전에 저장하지 못했습니다: {e}");
        }
        self.end_session(at_ms)
    }

    pub fn with_store(path: &Path, store: Store, text: &str, purpose_raw: &str) -> Self {
        let weights = Weights::default();
        Self {
            path: path.to_path_buf(),
            tracker: Tracker::new(text, weights),
            trigger: TriggerState::default(),
            trigger_cfg: TriggerConfig::default(),
            weights,
            purpose: Purpose::parse(purpose_raw),
            out_of_sync: false,
            known: keyword::keywords(text).into_iter().collect(),
            since: BTreeMap::new(),
            library: Vec::new(),
            library_due: None,
            marks: load_marks(&store),
            reviewing: false,
            last_review: None,
            suggesting: false,
            last_suggest: None,
            beside: false,
            last_beside: None,
            last_edit: None,
            predicted_due: Vec::new(),
            unsaved: false,
            resending: false,
            on_disk: None,
            kept_at: None,
            session: None,
            prov: Provenance::unknown(text),
            previews: HashMap::new(),
            store,
        }
    }

    /// 저장해 둔 작성 출처를 읽는다. 그 뒤 앱 밖에서 글이 바뀌었으면 바뀐 가운데만 "모름"으로 둔다
    fn load_provenance(&mut self, text: &str) -> Result<(), String> {
        if let Some(p) = self.provenance_for(text)? {
            self.prov = p;
        }
        Ok(())
    }

    /// 저장해 둔 작성 출처를 이 글에 맞춘 것
    pub(crate) fn provenance_for(&self, text: &str) -> Result<Option<Provenance>, String> {
        let saved = self
            .store
            .saved_spans()
            .map_err(|e| format!("기록을 읽지 못했습니다: {e}"))?;
        let Some(saved) = saved else { return Ok(None) };
        let spans: Option<Vec<Span>> = saved
            .spans
            .iter()
            .map(|r| {
                Some(Span {
                    start: r.start,
                    end: r.end,
                    origin: serde_json::from_value(Value::String(r.origin.clone())).ok()?,
                    make: r.make,
                })
            })
            .collect();
        let prov = spans.and_then(|s| Provenance::from_spans(&s, &saved.text));
        Ok(prov.map(|mut p| {
            if saved.hash != doc_hash(text) {
                p.resync(&saved.text, text);
            }
            p
        }))
    }

    /// 써줘 미리보기 글. 이번에 받은 것이 없으면 기록(made 이벤트)에서 찾는다
    pub(crate) fn preview_text(&self, make: i64) -> Option<String> {
        preview_text(&self.store, &self.previews, make)
    }

    /// 본문 사본이 편집기와 어긋났다(다시 맞출 때까지 자리를 믿을 수 없다)
    pub(crate) fn is_out_of_sync(&self) -> bool {
        self.out_of_sync
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 패널 "지금". 모델을 부르지 않는다
    pub fn now(&self, clock: Clock) -> Result<Now, String> {
        let typed_today = self
            .store
            .typed_chars_since(clock.day_start_ms)
            .map_err(|e| format!("기록을 읽지 못했습니다: {e}"))?;
        let decision = trigger::decide(&self.trigger_cfg, &self.trigger, clock.now_ms);
        let human = self.human_doc();
        // 블록 자리 줄은 글이 아니다(본문 글자 수에서 뺀다)
        let body = crate::block::without_markers(self.tracker.doc());
        Ok(now::compute(&now::Input {
            doc: &body,
            human: &human,
            purpose: &self.purpose,
            hesitations: self.tracker.hesitations(),
            typed_today,
            decision: &decision,
            threshold: self.trigger_cfg.threshold,
        }))
    }

    pub fn purpose_view(&self) -> Result<PurposeView, String> {
        let kind = if self.purpose.raw.is_empty() {
            PurposeKind::Essay
        } else {
            purpose::kind_of(&self.purpose.raw)
        };
        let names = purpose::field_names(kind);
        let mut fields: Vec<(String, String)> = names
            .iter()
            .map(|n| (n.to_string(), self.purpose.get(n).unwrap_or("").to_string()))
            .collect();
        for (n, v) in &self.purpose.fields {
            if !names.contains(&n.as_str()) {
                fields.push((n.clone(), v.clone()));
            }
        }
        let version = self
            .store
            .purpose_version()
            .map_err(|e| format!("기록을 읽지 못했습니다: {e}"))?;
        Ok(PurposeView {
            kind,
            fields,
            version,
            layouts: Layouts {
                paper: purpose::field_names(PurposeKind::Paper),
                essay: purpose::field_names(PurposeKind::Essay),
            },
        })
    }

    /// 목적을 저장한다. 바뀌었으면 새 버전과 "목적 수정" 신호(+5)를 남긴다
    pub fn save_purpose(
        &mut self,
        kind: PurposeKind,
        values: &[(String, String)],
        clock: Clock,
    ) -> Result<(PurposeView, Status), String> {
        self.in_place()?;
        let file = purpose_path(&self.path);
        // 여는 사이에 밖에서 적은 메모도 남게 지금 파일을 본다
        let old = match decode::read_text(&file) {
            Ok(t) => t,
            // 읽지 못한 메모를 덮어 없애지 않는다
            Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
                return Err(format!("목적.txt: {}", io_why(&e)));
            }
            Err(_) => self.purpose.raw.clone(),
        };
        let raw = purpose::render(&old, kind, values);
        write_atomically(&file, &raw)?;
        let changed = self
            .store
            .add_purpose_version(clock.now_ms, &raw)
            .map_err(err)?
            .is_some();
        self.purpose = Purpose::parse(&raw);
        let mut signals = 0;
        if changed {
            let s = Signal::PurposeEdited;
            self.trigger.purpose_edited = true;
            let w = self.weights.weight(&s);
            self.trigger.add(w);
            self.store
                .append_event(
                    clock.now_ms,
                    kind::SIGNAL,
                    &json!({ "signal": s, "weight": w }).to_string(),
                )
                .map_err(err)?;
            signals = 1;
        }
        let mut status = self.status(signals);
        status.now = Some(self.now(clock)?);
        Ok((self.purpose_view()?, status))
    }

    /// 편집을 기록하고 신호를 모은다. `idle`이 있으면 입력이 멈춘 것으로 보고
    /// 지우기 구간을 닫고 "지금"을 계산해 돌려준다
    ///
    /// 실패하면 화면은 같은 편집을 다시 보낸다. 그때 사본에 두 번 넣지 않게 [`Session::will_resend`]로 표시한다
    pub fn record(&mut self, edits: &[Edit], idle: Option<Clock>) -> Result<Status, String> {
        if !edits.is_empty() {
            self.unsaved = true;
            // 다시 받은 편집은 기록만 한다. 사본은 화면이 본문으로 맞춘다
            self.out_of_sync |= self.resending;
        }
        let done = self.record_edits(edits, idle);
        match &done {
            Ok(_) if !edits.is_empty() => self.resending = false,
            Err(_) => self.will_resend(edits),
            _ => {}
        }
        done
    }

    /// 편집을 받았지만 화면에는 실패로 답한다: 화면이 다시 보내므로 사본을 믿지 않는다
    pub fn will_resend(&mut self, edits: &[Edit]) {
        if !edits.is_empty() {
            self.resending = true;
            self.out_of_sync = true;
        }
    }

    fn record_edits(&mut self, edits: &[Edit], idle: Option<Clock>) -> Result<Status, String> {
        let mut rows: Vec<(u64, &str, String)> = Vec::new();
        let mut signals: Vec<(u64, Signal)> = Vec::new();

        for e in edits {
            let (k, how) = self.origin_of(e);
            let mut data =
                json!({ "pos": e.pos, "del": e.deleted, "ins": e.inserted, "via": e.via });
            if let Some(m) = e.make {
                data["make"] = json!(m);
            }
            rows.push((e.at_ms, k, data.to_string()));
            self.trigger.input(e.at_ms);
            if self.out_of_sync {
                continue; // 다시 맞출 때까지 기록만 한다
            }
            // 사람이 쓰지 않은 글(AI, 붙여넣음)을 지우는 것은 망설임이 아니다
            let human =
                e.via.is_human() && self.prov.is_human(e.pos, e.deleted.encode_utf16().count());
            match self.tracker.apply_as(e, human) {
                Ok(s) => {
                    signals.extend(s.into_iter().map(|s| (e.at_ms, s)));
                    self.last_edit = Some(e.pos + e.inserted.encode_utf16().count());
                    if self
                        .prov
                        .apply(e.pos, &e.deleted, &e.inserted, how)
                        .is_err()
                    {
                        self.out_of_sync = true;
                    }
                }
                Err(_) => self.out_of_sync = true,
            }
        }
        if let Some(c) = idle {
            self.trigger.chars = self.human_chars();
            signals.extend(self.tracker.idle().into_iter().map(|s| (c.now_ms, s)));
            if !self.out_of_sync {
                let (store, previews) = (&self.store, &self.previews);
                for m in self
                    .prov
                    .settle(self.tracker.doc(), |id| preview_text(store, previews, id))
                {
                    rows.push((
                        c.now_ms,
                        kind::AI_REWRITTEN,
                        json!({ "make": m }).to_string(),
                    ));
                }
                signals.extend(self.new_keywords().into_iter().map(|s| (c.now_ms, s)));
            }
        }

        let count = signals.len();
        for (at, s) in signals {
            let w = self.weights.weight(&s);
            self.trigger.add(w);
            *self.since.entry(signal_name(&s)).or_default() += 1;
            let k = if s == Signal::ParagraphDone {
                kind::PARAGRAPH_DONE
            } else {
                kind::SIGNAL
            };
            let mut data = json!({ "signal": s, "weight": w });
            // 망설인 자리의 문장을 같이 남긴다(반박할 주장의 망설임). 이 컴퓨터 밖으로 나가지 않는다
            if let Signal::Deleted { text } = &s
                && let Some(h) = self
                    .tracker
                    .hesitations()
                    .iter()
                    .rev()
                    .find(|h| &h.deleted == text)
                    .cloned()
            {
                data["sentence"] = json!(h.sentence);
                self.marks.push(Mark {
                    sentence: h.sentence,
                    deleted: h.deleted,
                });
            }
            rows.push((at, k, data.to_string()));
        }
        self.store.append_events(rows).map_err(err)?;
        let mut status = self.status(count);
        if let Some(c) = idle {
            status.now = Some(self.now(c)?);
            // 판정을 먼저 한다: 적중한 예측의 카드가 같은 멈춤에 "모은 것"으로 나온다
            if !self.out_of_sync {
                self.note_edited_claims(c.now_ms)?;
                self.judge_predictions(c.now_ms)?;
            }
            status.cards = Some(self.cards()?);
            status.predictions = Some(self.predictions_view()?);
            if self.reviewing {
                status.review = Some(self.review_view()?);
            }
        }
        Ok(status)
    }

    /// 편집이 남길 이벤트 종류와 넣는 글의 출처.
    /// AI 편집은 이번(또는 기록에 있는) 미리보기와 글자 하나까지 같아야 AI 구간이 된다(앞뒤 공백·줄바꿈은 화면이
    /// 문단으로 넣으려고 붙일 수 있다). 다르면 "모름"으로 두고 따로 남긴다
    pub(crate) fn origin_of(&self, e: &Edit) -> (&'static str, Insert) {
        let ai = |origin, k| {
            let same = e
                .make
                .and_then(|m| self.preview_text(m))
                .is_some_and(|t| !t.trim().is_empty() && t.trim() == e.inserted.trim());
            let shape = origin == Origin::AiEdit || e.deleted.is_empty();
            if same && shape {
                (k, Insert::As(origin, e.make))
            } else {
                (kind::AI_UNVERIFIED, Insert::As(Origin::Unknown, None))
            }
        };
        match e.via {
            Via::Type | Via::Delete | Via::Replace => (kind::EDIT, Insert::As(Origin::Human, None)),
            Via::Paste => (kind::PASTE, Insert::Paste),
            Via::Drop => (kind::EDIT, Insert::As(Origin::Paste, None)),
            Via::Undo | Via::Redo | Via::Other => (kind::EDIT, Insert::Restore),
            Via::AiWrite => ai(Origin::AiWrite, kind::AI_INSERT),
            Via::AiEdit => ai(Origin::AiEdit, kind::AI_REPLACE),
            // 블록 자리 줄은 글이 아니다: 사람 구간이 아니게 두어 신호에서 뺀다
            Via::Block if self.is_block_insert(&e.deleted, &e.inserted) => {
                (kind::BLOCK_INSERT, Insert::As(Origin::AiWrite, None))
            }
            // 출처 번호와 목록도 글쓴이가 지은 말이 아니다
            Via::Cite if crate::cite::is_cite_insert(&e.deleted, &e.inserted) => {
                (kind::EDIT, Insert::As(Origin::AiWrite, None))
            }
            Via::Block | Via::Cite => (kind::AI_UNVERIFIED, Insert::As(Origin::Unknown, None)),
        }
    }

    /// 사람이 쓴 글만 남긴 본문. 신호와 초점은 여기서 센다
    /// 블록 자리 줄도 늘 가린다: 예전 기록에서 자리 줄이 출처 "모름"으로 남았어도 사람 글로 세지 않게
    pub(crate) fn human_doc(&self) -> String {
        let masked = self.prov.mask(self.tracker.doc());
        if !masked.contains("[[블록 ") {
            return masked;
        }
        masked
            .split('\n')
            .map(|l| {
                if crate::block::marker_id(l).is_some() {
                    " ".repeat(l.chars().count())
                } else {
                    l.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// 처음 나온 키워드. 모두 아는 것으로 넣되, 신호는 [`MAX_NEW_KEYWORDS`]개까지만 낸다.
    /// 사람이 쓴 구간에서만 센다
    fn new_keywords(&mut self) -> Vec<Signal> {
        let mut out = Vec::new();
        for w in keyword::keywords(&self.human_doc()) {
            if self.known.insert(w.clone()) && out.len() < MAX_NEW_KEYWORDS {
                out.push(Signal::NewKeyword { word: w });
            }
        }
        out
    }

    /// 멈췄을 때 부른다. 보낼 때가 되었으면 묶음을 만들고, 호출 기준을 기록하고, 무게를 비운다.
    /// `hold`가 있으면(수집 중, 하루 한도, 연결 끊김) 보내지 않고 그 이유를 기록한다.
    /// 이때 무게는 그대로 두고 대기 시간만 다시 센다(같은 이유를 멈출 때마다 기록하지 않게)
    pub fn take_collect(
        &mut self,
        clock: Clock,
        hold: Option<String>,
    ) -> Result<Option<Pending>, String> {
        let d = trigger::decide(&self.trigger_cfg, &self.trigger, clock.now_ms);
        if !d.send || self.out_of_sync {
            return Ok(None);
        }
        let reason = self.reason(&d, hold.as_deref());
        self.store
            .append_event(clock.now_ms, kind::TRIGGER, &reason.to_string())
            .map_err(err)?;
        // 서재는 컴퓨터 안이라 두뇌 한도와 상관없이 찾는다
        let now = self.now(clock)?;
        let anchor = self.anchor(&now);
        self.library_due = Some(crate::library::LibraryAsk {
            terms: now.focus.clone(),
            anchor: anchor.clone(),
            reason: reason.clone(),
        });
        if hold.is_some() {
            self.trigger.last_call_ms = Some(clock.now_ms);
            return Ok(None);
        }
        self.trigger.fired(clock.now_ms);
        self.since.clear();

        let doc = self.tracker.doc().to_string();
        // 최근 문단은 사람이 쓴 것만(AI 문단을 따라 자료를 모으지 않는다)
        let paras = paragraphs(&self.human_doc());
        let recent: Vec<String> = paras
            .iter()
            .skip(paras.len().saturating_sub(RECENT_PARAGRAPHS))
            .cloned()
            .collect();
        let packet = CollectPacket {
            purpose: self.purpose.raw.clone(),
            pins: self
                .store
                .pins()
                .map_err(|e| format!("기록을 읽지 못했습니다: {e}"))?,
            recent: recent.clone(),
            focus: self.here_sentences(&now),
            search_terms: now.focus.clone(),
            explore: d.explore,
        };
        Ok(Some(Pending {
            path: self.path.clone(),
            packet,
            draft: doc,
            reason,
            anchor,
        }))
    }

    /// 지금 머무는 문단에서 망설인 문장, 최근 것부터. 없으면 마지막으로 고친 문장.
    /// 사람이 쓴, 지금 본문에 있는 문장만이다. 다른 문단에서 고치다 만 문장, 이미 지운 문장, 지운 표현은 보내지 않는다
    fn here_sentences(&self, now: &Now) -> Vec<String> {
        let doc = self.tracker.doc();
        let pieces = place::pieces(doc, FULL_CHARS);
        let Some((at, here)) = self
            .last_edit
            .and_then(|at| Some((at, pieces.get(place::here(&pieces, at))?)))
        else {
            return Vec::new();
        };
        let [from, to] = here.range;
        let human = self.human_doc();
        let own = |s: &String| !s.trim().is_empty() && human.contains(s.as_str());
        let mut out: Vec<String> = Vec::new();
        for h in &now.hesitations {
            let s = sentence_at(doc, h.pos);
            if (from..=to).contains(&h.pos) && own(&s) && !out.contains(&s) {
                out.push(s);
            }
        }
        if out.is_empty() {
            out.extend(Some(sentence_at(doc, at.clamp(from, to))).filter(own));
        }
        out
    }

    /// 카드를 만든 계기: 지금 머무는 문장, 없으면 사람이 쓴 마지막 문단
    pub(crate) fn anchor(&self, now: &Now) -> String {
        self.here_sentences(now)
            .into_iter()
            .next()
            .or_else(|| paragraphs(&self.human_doc()).last().cloned())
            .unwrap_or_default()
    }

    /// 호출 기준: 결정, 지난 호출 뒤 신호 종류별 개수, 보내지 않은 이유
    fn reason(&self, d: &Decision, hold: Option<&str>) -> Value {
        json!({
            "send": hold.is_none(),
            "held": hold,
            "explore": d.explore,
            "weight": d.weight,
            "threshold": self.trigger_cfg.threshold,
            "signals": self.since,
            "call": self.trigger.calls + 1,
        })
    }

    /// 수집 결과를 쌓는다. 같은 주소의 카드는 다시 쌓지 않는다. 버린 카드와 실패도 기록한다.
    /// 새로 쌓은 카드 수와, 버린 카드의 까닭과 수(많은 것부터)를 돌려준다
    pub fn add_gathered(
        &mut self,
        p: &Pending,
        result: &Result<Routed<Gathered>, BrainError>,
        at_ms: u64,
    ) -> Result<GatherCount, String> {
        let routed = match result {
            Ok(r) => r,
            Err(e) => {
                self.store
                    .append_event(
                        at_ms,
                        kind::COLLECT_FAILED,
                        &json!({ "why": e.to_string(), "reason": p.reason }).to_string(),
                    )
                    .map_err(err)?;
                return Ok(GatherCount::default());
            }
        };
        let who = format!("{}/{}", routed.brain, routed.model);
        // 곧 다룰 주제 예측. 그 주제를 위해 찾은 카드는 예측에 묶여 접힌다
        let predicted = self.add_predictions(&routed.answer, &who, &p.anchor, at_ms)?;
        let mut known = self.store.card_locators().map_err(err)?;
        let mut rows: Vec<(u64, &str, String)> = Vec::new();
        let mut added = 0;
        let mut whys: BTreeMap<DropKind, usize> = BTreeMap::new();
        for (i, c) in routed.answer.kept.iter().enumerate() {
            if c.sources.iter().any(|s| known.contains(&s.url)) {
                let data = json!({ "model": who, "card": c, "why": "already_collected" });
                *whys.entry(DropKind::Known).or_default() += 1;
                rows.push((at_ms, kind::BLOCKED, data.to_string()));
                continue;
            }
            known.extend(c.sources.iter().map(|s| s.url.clone()));
            let sources: Vec<Source> = c
                .sources
                .iter()
                .map(|s| Source {
                    title: s.title.clone(),
                    locator: s.url.clone(),
                    quote: Some(s.quote.clone()),
                })
                .collect();
            let mut reason = p.reason.clone();
            if let Some(id) = c.next.and_then(|k| predicted.get(k - 1).copied().flatten())
                && let Some(o) = reason.as_object_mut()
            {
                o.insert("predict".into(), json!(id));
            }
            let id = self.add_card(
                NewCard {
                    seed: format!("{at_ms}:{i}:{}", c.sources[0].url),
                    kind: c.kind,
                    about: c.about.clone(),
                    summary: c.summary.clone(),
                    sources: &sources,
                    keywords: &p.packet.search_terms,
                    anchor: &p.anchor,
                    reason: &reason,
                },
                at_ms,
            )?;
            rows.push((
                at_ms,
                kind::CARD_ADDED,
                json!({ "id": id, "model": who }).to_string(),
            ));
            added += 1;
        }
        for (c, why) in &routed.answer.dropped {
            *whys.entry(why.kind()).or_default() += 1;
            let data = json!({ "model": who, "card": c, "why": why });
            rows.push((at_ms, kind::BLOCKED, data.to_string()));
        }
        for (n, why) in &routed.answer.next_dropped {
            let data = json!({ "model": who, "next": n, "why": why });
            rows.push((at_ms, kind::BLOCKED, data.to_string()));
        }
        self.store.append_events(rows).map_err(err)?;
        let mut dropped: Vec<(DropKind, usize)> = whys.into_iter().collect();
        dropped.sort_by_key(|&(_, n)| std::cmp::Reverse(n));
        Ok(GatherCount { added, dropped })
    }

    /// "모은 것"의 카드, 최근 것부터. 빗나간 예측에 묶인 카드는 맨 뒤에 둔다
    /// (맥락에 넣는 앞의 몇 장을 차지하지 않게). 열린 예측에 묶인 카드(접어 둔 것)는 빠진다.
    /// 치운 카드(`Bad`)도 들어 있다: 화면은 접어 두고, 두뇌에 보내는 쪽은 저마다 거른다
    pub fn cards(&self) -> Result<Vec<Card>, String> {
        let (mut cards, missed) = self.split_cards()?;
        cards.extend(missed);
        Ok(cards)
    }

    /// 카드를 치우거나(`off`) 되돌린다. 치운 카드는 두뇌에 보내지 않는다. 같은 자료를 다시 모으지 않게 지우지는 않는다
    pub fn set_card_off(&mut self, card: &str, off: bool, at_ms: u64) -> Result<(), String> {
        let status = if off {
            CardStatus::Bad
        } else {
            CardStatus::New
        };
        let found = self
            .store
            .set_card_status(card, &enum_name(&status))
            .map_err(err)?;
        if !found {
            return Err("이 글에 없는 카드입니다".into());
        }
        let data = json!({ "card": card, "off": off }).to_string();
        self.store
            .append_event(at_ms, kind::CARD_OFF, &data)
            .map_err(err)?;
        Ok(())
    }

    /// 지금 글을 위해 모은 카드 수. 빗나간 예측의 카드가 "모은 것"에 나온 것은 새 자료가 아니다
    pub(crate) fn gathered_count(&self) -> Result<usize, String> {
        Ok(self.split_cards()?.0.len())
    }

    /// 카드 하나의 `index`번째(0부터) 출처 주소. 접어 둔 카드도 본다
    pub fn source_address(&self, card: &str, index: usize) -> Result<String, String> {
        self.all_cards()?
            .into_iter()
            .find(|c| c.id == card)
            .and_then(|c| c.sources.into_iter().nth(index))
            .map(|s| s.locator)
            .ok_or_else(|| "이 글에 없는 출처입니다".into())
    }

    /// 쌓인 카드 모두(접어 둔 것 포함), 최근 것부터
    pub(crate) fn all_cards(&self) -> Result<Vec<Card>, String> {
        let rows = self
            .store
            .cards()
            .map_err(|e| format!("기록을 읽지 못했습니다: {e}"))?;
        Ok(rows.into_iter().filter_map(card_of).collect())
    }

    /// 편집기 본문으로 사본을 맞춘다
    pub fn resync(&mut self, text: &str) -> Status {
        self.unsaved |= self.tracker.doc() != text;
        self.prov.resync(self.tracker.doc(), text);
        self.tracker.resync(text);
        self.out_of_sync = false;
        // 어긋난 동안의 편집은 이어 붙일 수 없다. 갑자기 꺼지면 이 글부터 되살린다
        if let Err(e) = self.mark_base(text, self.unsaved, now_ms()) {
            eprintln!("맞춘 글을 기록하지 못했습니다: {e}");
        }
        self.status(0)
    }

    /// 화면이 저장하지 못할 때(화면이 멈춤, 묻지 않고 꺼짐) 앱이 든 본문 사본으로 저장한다.
    /// 받은 편집이 없으면 쓰지 않는다(그사이 밖에서 고친 글을 덮지 않게).
    /// 사본이 어긋났으면 믿을 수 없으므로 저장하지 않는다. 파일과 같으면 쓰지 않는다. 저장했으면 `true`
    pub fn save_own_copy(&mut self, at_ms: u64) -> Result<bool, String> {
        if !self.unsaved {
            return Ok(false);
        }
        if self.out_of_sync {
            return Err("본문 사본이 화면과 어긋나 저장하지 않았습니다".into());
        }
        let text = self.tracker.doc().to_string();
        if std::fs::read_to_string(&self.path).is_ok_and(|on_disk| on_disk == text) {
            return Ok(false);
        }
        self.save(&text, at_ms)?;
        Ok(true)
    }

    /// 저장한다. 임시 파일에 쓰고 바꿔 끼워서, 중간에 꺼져도 원래 글이 남는다. 덮기 전의 글은 때가 되면 옛 판으로 남긴다.
    /// 파일에 썼으면 저장한 것이다: 그 뒤 기록이 실패해도 실패라고 하지 않고 `notice`로 알린다
    pub fn save(&mut self, text: &str, at_ms: u64) -> Result<Status, String> {
        self.in_place()?;
        let kept = self.keep_version(text, at_ms)?;
        write_atomically(&self.path, text)?;
        self.on_disk = Some(blake3::hash(text.as_bytes()));
        self.unsaved = false;
        let noted = self.note_save(text, at_ms);
        let mut status = self.status(0);
        status.notice = match (kept, noted) {
            (Some((why, p)), _) => Some(format!(
                "{why}. 덮기 전 글: .yeobaek/판/{}",
                p.file_name().unwrap_or_default().to_string_lossy()
            )),
            (None, Err(e)) => Some(format!("저장했지만 기록하지 못했습니다: {e}")),
            _ => None,
        };
        Ok(status)
    }

    /// 글 폴더가 연 자리에 그대로 있는가. 앱 밖에서 이름을 바꾸거나 옮기면 쓸 곳이 없다.
    /// 글 옆에 폴더를 만들기 전에도 본다: 옛 이름으로 폴더를 새로 만들면 글이 두 폴더로 갈라지고, 이름을 되돌릴 수도 없다
    pub(crate) fn in_place(&self) -> Result<(), String> {
        let folder = match self.path.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => return Ok(()),
        };
        if folder.is_dir() {
            return Ok(());
        }
        Err(format!(
            "저장하지 못했습니다: 글 폴더 \u{201c}{}\u{201d}이(가) 제자리에 없습니다. 이름과 자리를 되돌리면 저장합니다",
            folder
                .file_name()
                .unwrap_or(folder.as_os_str())
                .to_string_lossy()
        ))
    }

    /// 파일의 글을 되살린 글로 바꾼 뒤([`crate::lost`]): 사본, 작성 출처, 기록을 맞춘다
    pub(crate) fn replaced(&mut self, text: &str, prov: Provenance, at_ms: u64) {
        self.tracker.resync(text);
        self.prov = prov;
        self.on_disk = Some(blake3::hash(text.as_bytes()));
        self.unsaved = false;
        self.kept_at = Some(at_ms);
        if let Err(e) = self.note_save(text, at_ms) {
            eprintln!("되살렸지만 기록하지 못했습니다: {e}");
        }
    }

    /// 덮기 전에 파일에 있던 글을 `.yeobaek/판/`에 남긴다: 이 세션의 첫 덮어쓰기, [`KEEP_EVERY_MS`]마다,
    /// [`KEEP_SHRINK`]자 넘게 줄어들 때, 앱 밖에서 고쳤을 때.
    /// 남기지 못해도 저장은 막지 않는다. 다만 밖에서 고친 글이면 막는다(덮으면 어디에도 없다). 밖에서 고쳤거나 UTF-8이 아니었으면 알릴 말과 남긴 곳을 돌려준다
    fn keep_version(
        &mut self,
        text: &str,
        at_ms: u64,
    ) -> Result<Option<(&'static str, PathBuf)>, String> {
        let Ok(old) = std::fs::read(&self.path) else {
            return Ok(None); // 없거나 읽지 못하면 남길 것이 없다
        };
        if old.is_empty() || old == text.as_bytes() {
            return Ok(None);
        }
        let outside = self.on_disk.is_some_and(|h| h != blake3::hash(&old));
        let due = self
            .kept_at
            .is_none_or(|t| at_ms.saturating_sub(t) >= KEEP_EVERY_MS);
        let shrinks = char_len(&String::from_utf8_lossy(&old)) > char_len(text) + KEEP_SHRINK;
        let recoded = std::str::from_utf8(&old).is_err();
        if !(outside || due || shrinks) {
            return Ok(None);
        }
        match write_version(&self.path, &old, at_ms) {
            Ok(p) => {
                self.kept_at = Some(at_ms);
                Ok(match (outside, recoded) {
                    (true, _) => Some(("앱 밖에서 고친 글을 덮었습니다", p)),
                    (_, true) => Some(("옛 인코딩의 글을 UTF-8로 저장했습니다", p)),
                    _ => None,
                })
            }
            Err(e) if outside => Err(format!(
                "앱 밖에서 고친 글을 옛 판으로 남기지 못해 저장하지 않았습니다: {e}"
            )),
            Err(e) => {
                eprintln!("옛 판을 남기지 못했습니다: {e}");
                Ok(None)
            }
        }
    }

    /// 저장한 글로 사본을 맞추고 저장 이벤트와 작성 출처를 남긴다
    fn note_save(&mut self, text: &str, at_ms: u64) -> Result<(), String> {
        self.prov.resync(self.tracker.doc(), text);
        let drifted = self.tracker.resync(text) || self.out_of_sync;
        self.out_of_sync = false;
        let data = json!({
            "hash": blake3::hash(text.as_bytes()).to_hex().to_string(),
            "chars": char_len(text),
            "drifted": drifted,
        });
        self.store
            .append_event(at_ms, kind::SAVE, &data.to_string())
            .map_err(err)?;
        let rows: Vec<SpanRow> = self
            .prov
            .spans()
            .into_iter()
            .map(|s| SpanRow {
                start: s.start,
                end: s.end,
                origin: enum_name(&s.origin),
                make: s.make,
            })
            .collect();
        self.store
            .save_spans(at_ms, &doc_hash(text), text, &rows)
            .map_err(|e| format!("작성 출처를 기록하지 못했습니다: {e}"))
    }

    fn status(&self, signals: usize) -> Status {
        Status {
            weight: self.trigger.weight,
            signals,
            out_of_sync: self.out_of_sync,
            now: None,
            cards: None,
            review: None,
            predictions: None,
            notice: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn store(&self) -> &Store {
        &self.store
    }
}

/// 신호 종류 이름(기록용). `Signal`의 serde 이름과 같다
/// 기록에 남은 망설인 흔적(문장을 같이 남긴 것만). 최근 [`MAX_MARKS`]개
fn load_marks(store: &Store) -> Vec<Mark> {
    store
        .recent_events(&[kind::SIGNAL], MAX_MARKS)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|e| {
            let v: Value = serde_json::from_str(&e.data).ok()?;
            (v["signal"]["kind"] == "deleted").then_some(())?;
            Some(Mark {
                sentence: v["sentence"].as_str()?.to_string(),
                deleted: v["signal"]["text"].as_str()?.to_string(),
            })
        })
        .collect()
}

pub(crate) fn doc_hash(text: &str) -> String {
    blake3::hash(text.as_bytes()).to_hex().to_string()
}

fn preview_text(store: &Store, previews: &HashMap<i64, String>, make: i64) -> Option<String> {
    if let Some(t) = previews.get(&make) {
        return Some(t.clone());
    }
    let row = store.event_by(kind::MADE, "make", make).ok()??;
    let v: Value = serde_json::from_str(&row.data).ok()?;
    Some(v.get("text")?.as_str()?.to_string())
}

fn signal_name(s: &Signal) -> &'static str {
    match s {
        Signal::NewKeyword { .. } => "new_keyword",
        Signal::Deleted { .. } => "deleted",
        Signal::LongPause { .. } => "long_pause",
        Signal::ParagraphDone => "paragraph_done",
        Signal::PurposeEdited => "purpose_edited",
    }
}

/// 값 하나짜리 enum의 serde 이름("evidence", "new")
/// 새 카드 하나. 상태는 늘 "새것"이다([`Session::add_card`])
pub(crate) struct NewCard<'a> {
    /// 번호를 만드는 글. 같은 글이면 같은 번호다
    pub seed: String,
    pub kind: CardKind,
    pub about: String,
    pub summary: String,
    pub sources: &'a [Source],
    pub keywords: &'a [String],
    pub anchor: &'a str,
    pub reason: &'a Value,
}

/// 답과 함께 온 카드를 남기는 일. 역할마다(대화, 써줘, 블록, 읽기…) 같다
impl Session {
    /// 카드를 쌓고 번호를 돌려준다. `card_added` 기록은 부르는 쪽이 남긴다(어디서 왔는지가 다르다)
    pub(crate) fn add_card(&self, c: NewCard, at_ms: u64) -> Result<String, String> {
        let id = blake3::hash(c.seed.as_bytes()).to_hex()[..16].to_string();
        let list = |v: serde_json::Result<String>| v.unwrap_or_else(|_| "[]".into());
        self.store
            .add_card(&CardRow {
                id: id.clone(),
                kind: enum_name(&c.kind),
                about: c.about,
                summary: c.summary,
                sources: list(serde_json::to_string(c.sources)),
                keywords: list(serde_json::to_string(c.keywords)),
                anchor_text: c.anchor.to_string(),
                status: enum_name(&CardStatus::New),
                trigger_reason: c.reason.to_string(),
                created_at: at_ms,
            })
            .map_err(err)?;
        Ok(id)
    }
}

pub(crate) fn usage_row(u: &Usage) -> UsageRow {
    UsageRow {
        input: u.input,
        output: u.output,
        cache_read: u.cache_read,
        searches: u.searches,
    }
}

pub(crate) fn err(e: yeobaek_store::Error) -> String {
    format!("기록하지 못했습니다: {e}")
}

pub(crate) fn enum_name<T: Serialize>(v: &T) -> String {
    serde_json::to_value(v)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

/// 표의 한 줄을 카드로. 읽을 수 없는 줄은 건너뛴다(기록은 남아 있다)
fn card_of(r: CardRow) -> Option<Card> {
    Some(Card {
        id: r.id,
        kind: serde_json::from_value(Value::String(r.kind)).ok()?,
        about: r.about,
        summary: r.summary,
        sources: serde_json::from_str(&r.sources).ok()?,
        keywords: serde_json::from_str(&r.keywords).unwrap_or_default(),
        anchor_text: r.anchor_text,
        status: serde_json::from_value(Value::String(r.status)).ok()?,
        trigger_reason: r.trigger_reason,
        created_at_ms: r.created_at,
    })
}

/// 임시 파일에 쓰고 바꿔 끼운다. 중간에 꺼져도 원래 파일이 남는다
pub(crate) fn write_atomically(path: &Path, text: &str) -> Result<(), String> {
    let mut tmp = path.as_os_str().to_os_string();
    tmp.push(".yeobaek-tmp");
    let tmp = PathBuf::from(tmp);
    // 이름을 바꾸기 전에 디스크에 내려 쓴다. 전원이 나가도 빈 글이 남지 않게
    std::fs::File::create(&tmp)
        .and_then(|f| write_synced(f, text.as_bytes()))
        .and_then(|()| std::fs::rename(&tmp, path))
        .map_err(|e| format!("저장하지 못했습니다: {}", io_why(&e)))
}

/// 파일을 읽고 쓰지 못한 까닭. 흔한 것만 우리말로, 나머지는 시스템이 준 말 그대로
pub(crate) fn io_why(e: &std::io::Error) -> String {
    use std::io::ErrorKind::*;
    match e.kind() {
        NotFound => "그 자리에 없습니다".into(),
        PermissionDenied => "이 폴더에 쓰거나 읽을 권한이 없습니다".into(),
        ReadOnlyFilesystem => "읽기만 되는 디스크입니다".into(),
        StorageFull | QuotaExceeded => "디스크가 가득 찼습니다".into(),
        InvalidData => "글자를 알아볼 수 없습니다. 다른 편집기에서 UTF-8로 저장해 주세요".into(),
        _ => e.to_string(),
    }
}

fn write_synced(mut f: std::fs::File, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    f.write_all(bytes)?;
    f.sync_all()
}

/// 파일 이름에 쓰는 시각
fn stamp(at_ms: u64) -> String {
    jiff::Timestamp::from_millisecond(at_ms as i64)
        .map(|t| t.to_zoned(jiff::tz::TimeZone::system()))
        .map(|t| t.strftime("%Y-%m-%d %H.%M.%S").to_string())
        .unwrap_or_else(|_| at_ms.to_string())
}

/// 깨진 기록을 옮겨 둘 자리: 같은 폴더의 `<파일>.db.깨짐 <시각>`. 이미 있는 것과 겹치지 않는다
fn aside_path(db: &Path, at_ms: u64) -> PathBuf {
    let mut name = db.as_os_str().to_os_string();
    name.push(format!(".깨짐 {}", stamp(at_ms)));
    let mut to = PathBuf::from(&name);
    let mut n = 1;
    while to.exists() {
        n += 1;
        let mut again = name.clone();
        again.push(format!(" ({n})"));
        to = PathBuf::from(again);
    }
    to
}

/// 옛 판 하나를 글 옆 `.yeobaek/판/<파일>.<시각>.txt`에 쓴다. 이미 있는 판은 덮지 않는다
pub(crate) fn write_version(file: &Path, bytes: &[u8], at_ms: u64) -> Result<PathBuf, String> {
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let dir = file.with_file_name(yeobaek_store::RECORD_DIR).join("판");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let at = stamp(at_ms);
    let mut n = 1;
    loop {
        let again = if n == 1 {
            String::new()
        } else {
            format!(" ({n})")
        };
        let to = dir.join(format!("{name}.{at}{again}.txt"));
        match std::fs::File::create_new(&to) {
            Ok(f) => {
                return write_synced(f, bytes)
                    .map(|()| to)
                    .map_err(|e| e.to_string());
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err(e.to_string()),
        }
    }
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 글 폴더의 `목적.txt`
pub fn purpose_path(file: &Path) -> PathBuf {
    file.with_file_name("목적.txt")
}

/// 글 옆 `.yeobaek/<파일>.db`
pub fn db_path(file: &Path) -> Result<PathBuf, String> {
    let name = file
        .file_name()
        .ok_or_else(|| format!("글 파일 이름이 없습니다: {}", file.display()))?;
    let mut db = name.to_os_string();
    db.push(".db");
    Ok(file.with_file_name(yeobaek_store::RECORD_DIR).join(db))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn session(text: &str) -> Session {
        Session::with_store(
            Path::new("/없음/본문.txt"),
            Store::open_in_memory().unwrap(),
            text,
            "",
        )
    }

    pub(crate) fn clock(now_ms: u64) -> Clock {
        Clock {
            now_ms,
            day_start_ms: 0,
        }
    }

    pub(crate) fn edit(at: u64, pos: usize, del: &str, ins: &str, via: Via) -> Edit {
        Edit {
            at_ms: at,
            pos,
            deleted: del.into(),
            inserted: ins.into(),
            via,
            make: None,
        }
    }

    #[test]
    fn edits_and_signals_are_recorded() {
        let mut s = session("주장 하나.");
        let n = "주장 하나.".encode_utf16().count();
        let st = s
            .record(
                &[
                    edit(0, n, "", "\n", Via::Type),
                    edit(1, n + 1, "", "\n", Via::Type),
                ],
                None,
            )
            .unwrap();
        assert_eq!(st.signals, 1);
        assert_eq!(st.weight, 3.0);
        assert_eq!(s.store().event_count(kind::EDIT).unwrap(), 2);
        assert_eq!(s.store().event_count(kind::PARAGRAPH_DONE).unwrap(), 1);
    }

    /// 글을 연 채 폴더 이름을 바꾸면: 무엇을 할지 말하고, 옛 이름의 폴더를 새로 만들지 않고, 되돌리면 이어서 저장한다
    #[test]
    fn a_renamed_folder_says_what_to_do_and_saving_goes_on_after_it_is_back() {
        let base = temp_dir("renamed");
        let (old, new) = (base.join("첫 글"), base.join("새 이름"));
        std::fs::create_dir(&old).unwrap();
        let path = old.join("본문.txt");
        std::fs::write(&path, "서론.").unwrap();
        let (mut s, _) = Session::open(&path).unwrap();
        std::fs::rename(&old, &new).unwrap();

        // 기록은 이어진다(글은 여기에라도 남는다)
        s.record(&[edit(1, 3, "", " 더 쓴 글.", Via::Type)], None)
            .unwrap();
        let text = s.tracker.doc().to_string();
        let info = crate::convert::PaperInfo {
            title_en: "x".into(),
            ..Default::default()
        };
        for e in [
            s.save(&text, 2).unwrap_err(),
            s.save_purpose(PurposeKind::Essay, &[], clock(3))
                .unwrap_err(),
            s.save_paper_info(&info).unwrap_err(),
        ] {
            assert!(e.contains("“첫 글”") && e.contains("되돌리면"), "{e}");
            assert!(!e.contains("os error"), "{e}");
        }
        assert!(!old.exists(), "옛 이름의 폴더를 새로 만들지 않는다");

        std::fs::rename(&new, &old).unwrap();
        s.save(&text, 4).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);

        // 새 이름을 그대로 두고 그 자리에서 다시 열면, 저장하지 못한 글을 되살릴 수 있다
        let n = text.encode_utf16().count();
        s.record(&[edit(5, n, "", " 마저 쓴 글.", Via::Type)], None)
            .unwrap();
        std::fs::rename(&old, &new).unwrap();
        s.leave(6).unwrap();
        let (s2, _) = Session::open(&new.join("본문.txt")).unwrap();
        assert_eq!(s2.lost_view().unwrap().unwrap().lost, " 마저 쓴 글.");
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_missing_file_is_told_in_words() {
        let e = Session::open(Path::new("/없는 폴더/본문.txt"))
            .err()
            .unwrap();
        assert_eq!(e, "그 자리에 없습니다 (/없는 폴더/본문.txt)");
    }

    /// 찾아 바꾼 말은 사람이 고른 말이다
    #[test]
    fn replaced_words_belong_to_the_writer() {
        let mut s = session("");
        s.record(&[edit(0, 0, "", "가로수 길", Via::Paste)], None)
            .unwrap();
        s.record(&[edit(1, 0, "가로수", "나무", Via::Replace)], None)
            .unwrap();
        assert!(s.human_doc().starts_with("나무"), "{:?}", s.human_doc());
        assert!(!s.human_doc().contains('길'));
        assert_eq!(s.store().event_count(kind::EDIT).unwrap(), 1);
    }

    #[test]
    fn paste_is_recorded_but_makes_no_signal() {
        let mut s = session("");
        let st = s
            .record(&[edit(0, 0, "", "붙여넣은 긴 문단.\n\n", Via::Paste)], None)
            .unwrap();
        assert_eq!(st.signals, 0);
        assert_eq!(s.store().event_count(kind::PASTE).unwrap(), 1);
    }

    #[test]
    fn deletion_signal_closes_on_idle() {
        let phrase = "아마 그럴지도 모른다";
        let mut s = session(phrase);
        let edits: Vec<Edit> = phrase
            .char_indices()
            .rev()
            .map(|(i, c)| {
                let pos = phrase[..i].encode_utf16().count();
                edit(0, pos, &c.to_string(), "", Via::Delete)
            })
            .collect();
        assert_eq!(s.record(&edits, None).unwrap().signals, 0);
        let st = s.record(&[], Some(clock(5_000))).unwrap();
        assert_eq!(st.signals, 1);
        assert_eq!(st.weight, 1.5);
        assert_eq!(s.store().event_count(kind::SIGNAL).unwrap(), 1);
    }

    #[test]
    fn now_is_only_computed_when_idle() {
        let mut s = session("");
        let typing = s.record(&[edit(1, 0, "", "모델은 문맥을 본다.", Via::Type)], None);
        assert!(
            typing.unwrap().now.is_none(),
            "타이핑 중에는 지금을 계산하지 않는다"
        );
        let idle = s.record(&[], Some(clock(5_000))).unwrap();
        let now = idle.now.unwrap();
        assert_eq!(now.today.typed, 11);
        assert!(now.focus.contains(&"모델".to_string()));
    }

    #[test]
    fn purpose_save_adds_version_and_weight_once() {
        let dir = temp_dir("purpose");
        let file = dir.join("본문.txt");
        std::fs::write(&file, "").unwrap();
        let (mut s, _) = Session::open(&file).unwrap();
        assert_eq!(s.purpose_view().unwrap().version, 0);
        assert_eq!(s.purpose_view().unwrap().kind, PurposeKind::Essay);

        let values = vec![(
            "하고 싶은 말".to_string(),
            "위치 인코딩이 원인이다".to_string(),
        )];
        let (view, st) = s
            .save_purpose(PurposeKind::Paper, &values, clock(10))
            .unwrap();
        assert_eq!(view.version, 1);
        assert_eq!(st.weight, 5.0);
        assert!(st.now.unwrap().purpose.has_topic);
        assert!(
            std::fs::read_to_string(dir.join("목적.txt"))
                .unwrap()
                .contains("위치 인코딩이 원인이다")
        );

        // 같은 내용을 다시 저장하면 버전도 무게도 늘지 않는다
        let (view, st) = s
            .save_purpose(PurposeKind::Paper, &values, clock(20))
            .unwrap();
        assert_eq!(view.version, 1);
        assert_eq!(st.weight, 5.0);

        // 다시 열면 목적이 읽힌다
        let (s2, _) = Session::open(&file).unwrap();
        let v = s2.purpose_view().unwrap();
        assert_eq!(v.version, 1);
        assert!(
            v.fields
                .iter()
                .any(|(n, val)| n == "하고 싶은 말" && val == "위치 인코딩이 원인이다")
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// 글을 연 뒤에 목적 파일 맨 위에 적은 메모도 저장해도 남는다
    #[test]
    fn purpose_save_keeps_a_memo_written_outside() {
        let dir = temp_dir("purpose-memo");
        let file = dir.join("본문.txt");
        std::fs::write(&file, "").unwrap();
        let (mut s, _) = Session::open(&file).unwrap();
        let values = vec![("쓰게 된 계기".to_string(), "지난여름".to_string())];
        s.save_purpose(PurposeKind::Essay, &values, clock(10))
            .unwrap();
        let at = purpose_path(&file);
        let noted = format!("먼저 볼 것\n{}", std::fs::read_to_string(&at).unwrap());
        std::fs::write(&at, &noted).unwrap();
        s.save_purpose(PurposeKind::Essay, &values, clock(20))
            .unwrap();
        assert_eq!(std::fs::read_to_string(&at).unwrap(), noted);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// 화면(ui/src/backend.ts)이 기대하는 JSON 모양
    #[test]
    fn json_shapes_match_the_ui_types() {
        let mut s = session("모델은 문맥을 본다.");
        let st = serde_json::to_value(s.record(&[], Some(clock(5_000))).unwrap()).unwrap();
        let now = &st["now"];
        assert!(now["focus"].is_array());
        assert!(now["hesitations"].is_array());
        assert!(now["purpose"]["has_topic"].is_boolean());
        assert!(now["today"]["typed"].is_number());
        assert_eq!(now["next"]["waiting_on"][0], "weight");
        assert!(now["next"]["threshold"].is_number());

        let v = serde_json::to_value(s.purpose_view().unwrap()).unwrap();
        assert_eq!(v["kind"], "essay");
        assert_eq!(v["fields"][0][0], "글 종류");
        assert_eq!(v["fields"][0][1], "");
        assert_eq!(v["layouts"]["essay"][7], "쓰게 된 계기");
        assert!(v["version"].is_number());

        // 화면이 보내는 목적 저장 인자
        let kind: PurposeKind = serde_json::from_str(r#""essay""#).unwrap();
        assert_eq!(kind, PurposeKind::Essay);
        let fields: Vec<(String, String)> =
            serde_json::from_str(r#"[["쓰게 된 계기","오래된 질문"]]"#).unwrap();
        assert_eq!(fields[0].1, "오래된 질문");
    }

    pub(crate) fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("yeobaek-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn own_copy_is_saved_only_when_it_can_be_trusted_and_differs() {
        let path = temp_dir("own-copy").join("본문.txt");
        std::fs::write(&path, "서론.").unwrap();
        let (mut s, _) = Session::open(&path).unwrap();
        assert!(!s.save_own_copy(1).unwrap(), "파일과 같으면 쓰지 않는다");

        let n = "서론.".encode_utf16().count();
        s.record(&[edit(2, n, "", " 닫기 직전.", Via::Type)], None)
            .unwrap();
        assert!(s.save_own_copy(3).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "서론. 닫기 직전.");
        assert_eq!(s.store().event_count(kind::SAVE).unwrap(), 1);

        // 사본이 어긋났으면 저장하지 않는다(파일은 그대로)
        s.record(&[edit(4, 0, "엉뚱", "", Via::Delete)], None)
            .unwrap();
        assert!(s.save_own_copy(5).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "서론. 닫기 직전.");
    }

    /// 기록을 넉넉히 쌓은 글. 돌려주는 것은 글, 기록 파일
    fn with_record(name: &str) -> (PathBuf, PathBuf) {
        let dir = temp_dir(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("본문.txt");
        std::fs::write(&path, "멀쩡한 본문.").unwrap();
        let (mut s, _) = Session::open(&path).unwrap();
        for i in 0..400 {
            let data = format!("{{\"n\":{i},\"글\":\"{}\"}}", "가".repeat(40));
            s.store.append_event(i, kind::ASK, &data).unwrap();
        }
        s.leave(500).unwrap();
        drop(s);
        let db = db_path(&path).unwrap();
        (path, db)
    }

    /// 화면이 여는 것과 같은 것들을 읽는다
    fn views(s: &mut Session, text: String) -> Result<String, String> {
        s.review_view()?;
        s.predictions_view()?;
        s.blocks_view()?;
        s.lost_view()?;
        s.purpose_view()?;
        s.now(clock(1))?;
        s.cards()?;
        s.chat_view(None, clock(1))?;
        Ok(text)
    }

    fn aside(db: &Path) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(db.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.to_string_lossy().contains(".깨짐 "))
            .collect();
        v.sort();
        v
    }

    /// 기록 파일이 어떻게 깨져도 본문은 열리고, 새 기록에 이어 쓰고, 깨진 기록은 그대로 남는다
    #[test]
    fn a_damaged_record_does_not_keep_the_text_from_opening() {
        let whole = |_: &mut Vec<u8>| {};
        let junk = |b: &mut Vec<u8>| b.fill(b'x');
        let cut = |b: &mut Vec<u8>| b.truncate(b.len() / 2);
        let holes = |b: &mut Vec<u8>| b[4096..].fill(0);
        type Harm<'a> = &'a dyn Fn(&mut Vec<u8>);
        let cases: [(&str, Harm, bool); 4] = [
            ("whole", &whole, false),
            ("junk", &junk, true),
            ("cut", &cut, true),
            ("holes", &holes, true),
        ];
        for (name, harm, damaged) in cases {
            let (path, db) = with_record(&format!("damaged-{name}"));
            let mut bytes = std::fs::read(&db).unwrap();
            harm(&mut bytes);
            std::fs::write(&db, &bytes).unwrap();
            let (mut s, text, moved) = Session::open_with(&path, views).unwrap();
            assert_eq!(text, "멀쩡한 본문.", "{name}");
            assert_eq!(moved.is_some(), damaged, "{name}");
            assert_eq!(aside(&db).len(), usize::from(damaged), "{name}");
            if let Some(m) = moved {
                let kept = db.with_file_name(m);
                assert_eq!(std::fs::read(kept).unwrap(), bytes, "{name}");
            }
            // 새 기록에 이어 쓰고, 다시 열면 깨졌다고 하지 않는다
            s.record(&[edit(600, 0, "", "새 ", Via::Type)], None)
                .unwrap();
            s.save("새 멀쩡한 본문.", 601).unwrap();
            s.leave(602).unwrap();
            drop(s);
            let (_, text, moved) = Session::open_with(&path, views).unwrap();
            assert_eq!((text.as_str(), moved), ("새 멀쩡한 본문.", None), "{name}");
            std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
        }
    }

    /// 깨진 것이 아니면 기록을 옮기지 않고 까닭을 그대로 말한다
    #[test]
    fn a_healthy_record_is_never_moved() {
        let (path, db) = with_record("not-damaged");
        let e = Session::open_with(&path, |_, _| Err::<(), _>("다른 까닭".to_string()));
        assert_eq!(e.err().as_deref(), Some("다른 까닭"));
        // 본문이 없다
        std::fs::remove_file(&path).unwrap();
        assert!(Session::open_with(&path, views).is_err());
        // 기록이 아직 없는 글
        let other = path.with_file_name("없는 글.txt");
        assert!(Session::open_with(&other, views).is_err());
        assert!(!db_path(&other).unwrap().exists());
        assert!(aside(&db).is_empty());
        assert!(db.is_file());
        // 여러 번 깨져도 앞의 것을 덮지 않는다
        let first = aside_path(&db, 1);
        std::fs::write(&first, "앞").unwrap();
        assert_ne!(aside_path(&db, 1), first);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    fn versions(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir.join(".yeobaek/판"))
            .map(|d| {
                d.flatten()
                    .map(|e| std::fs::read_to_string(e.path()).unwrap())
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v
    }

    /// git으로 관리하는 폴더의 글을 열어도 기록(지운 글)이 git에 잡히지 않는다
    #[test]
    fn records_are_hidden_from_git() {
        let dir = temp_dir("gitignore");
        let path = dir.join("a.md");
        std::fs::write(&path, "글").unwrap();
        let ignore = dir.join(".yeobaek/.gitignore");
        Session::open(&path).unwrap();
        let text = std::fs::read_to_string(&ignore).unwrap();
        assert!(text.lines().any(|l| l == "*"), "{text}");
        // 사용자가 바꾼 것은 그대로 둔다
        std::fs::write(&ignore, "내 규칙").unwrap();
        Session::open(&path).unwrap();
        assert_eq!(std::fs::read_to_string(&ignore).unwrap(), "내 규칙");
        // 쓰지 못해도 글은 열린다
        std::fs::remove_file(&ignore).unwrap();
        std::fs::create_dir(&ignore).unwrap();
        assert!(Session::open(&path).is_ok());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn old_versions_are_kept_at_first_save_every_ten_minutes_and_on_big_cuts() {
        let dir = temp_dir("versions");
        let path = dir.join("본문.txt");
        let long = "가".repeat(500);
        std::fs::write(&path, &long).unwrap();
        let (mut s, _) = Session::open(&path).unwrap();
        s.save(&long, 0).unwrap();
        assert!(versions(&dir).is_empty(), "그대로면 남길 것이 없다");
        s.save("짧게", 1).unwrap();
        assert_eq!(versions(&dir), [long.as_str()], "이 세션의 첫 덮어쓰기");
        s.save("둘", 2).unwrap();
        s.save(&long, 3).unwrap();
        assert_eq!(versions(&dir).len(), 1, "때가 안 되었다");
        s.save("다시 짧게", 4).unwrap();
        assert_eq!(
            versions(&dir),
            [long.clone(), long.clone()],
            "크게 줄었다. 같은 초여도 앞의 판을 덮지 않는다"
        );
        s.save("셋", 4 + KEEP_EVERY_MS).unwrap();
        assert_eq!(
            versions(&dir),
            [long.clone(), long, "다시 짧게".into()],
            "10분이 지났다"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_text_changed_outside_is_kept_before_it_is_overwritten() {
        let dir = temp_dir("outside");
        let path = dir.join("본문.txt");
        std::fs::write(&path, "처음.").unwrap();
        let (mut s, _) = Session::open(&path).unwrap();
        assert_eq!(s.save("처음. 하나.", 1).unwrap().notice, None);
        std::fs::write(&path, "밖에서 고침.").unwrap();
        // 앱에서 고친 것이 없으면 덮지 않는다
        assert!(!s.save_own_copy(2).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "밖에서 고침.");
        let st = s.save("처음. 둘.", 3).unwrap();
        assert!(st.notice.unwrap().contains(".yeobaek/판"));
        assert_eq!(versions(&dir), ["밖에서 고침.", "처음."]);
        // 남기지 못하면 덮지 않는다
        std::fs::write(&path, "또 밖에서.").unwrap();
        std::fs::remove_dir_all(dir.join(".yeobaek/판")).unwrap();
        std::fs::write(dir.join(".yeobaek/판"), "폴더가 아니다").unwrap();
        assert!(s.save("처음. 셋.", 4).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "또 밖에서.");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_text_in_the_old_korean_encoding_is_opened_and_its_original_is_kept() {
        let dir = temp_dir("cp949");
        let path = dir.join("본문.txt");
        let old = [0xbc, 0xad, 0xbf, 0xef]; // 서울
        std::fs::write(&path, old).unwrap();
        std::fs::write(purpose_path(&path), old).unwrap();
        let (mut s, text) = Session::open(&path).unwrap();
        assert_eq!((text.as_str(), s.purpose.raw.as_str()), ("서울", "서울"));
        assert_eq!(std::fs::read(&path).unwrap(), old, "열기만 하면 그대로");
        let notice = s.save("서울.", 1).unwrap().notice.unwrap();
        assert!(notice.starts_with("옛 인코딩의 글을 UTF-8로"), "{notice}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "서울.");
        let kept = std::fs::read_dir(dir.join(".yeobaek/판")).unwrap().next();
        assert_eq!(std::fs::read(kept.unwrap().unwrap().path()).unwrap(), old);
        assert_eq!(s.save("서울..", 2).unwrap().notice, None, "한 번만 알린다");
        // 읽지 못하는 목적은 덮지 않는다
        std::fs::write(purpose_path(&path), [0xff, 0x41]).unwrap();
        assert!(s.save_purpose(PurposeKind::Paper, &[], clock(3)).is_err());
        assert_eq!(std::fs::read(purpose_path(&path)).unwrap(), [0xff, 0x41]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_old_version_that_cannot_be_kept_does_not_stop_saving() {
        let dir = temp_dir("no-version");
        let path = dir.join("본문.txt");
        std::fs::write(&path, "처음.").unwrap();
        let (mut s, _) = Session::open(&path).unwrap();
        std::fs::write(dir.join(".yeobaek/판"), "폴더가 아니다").unwrap();
        s.save("다음.", 1).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "다음.");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn leaving_saves_what_the_screen_could_not() {
        let dir = temp_dir("leave");
        let path = dir.join("본문.txt");
        // 편집기는 줄바꿈을 한 글자로 센다. 사본도 같아야 자리가 맞는다
        std::fs::write(&path, "가\r\n나\r\n").unwrap();
        let (mut s, text) = Session::open(&path).unwrap();
        assert_eq!(text, "가\n나\n");
        s.leave(1).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "가\r\n나\r\n",
            "고치지 않았으면 그대로"
        );
        let st = s.record(&[edit(2, 3, "", "다", Via::Type)], None).unwrap();
        assert!(!st.out_of_sync);
        s.leave(3).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "가\n나다\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn edits_sent_again_are_not_applied_twice() {
        let path = temp_dir("resend").join("본문.txt");
        std::fs::write(&path, "가").unwrap();
        let (mut s, _) = Session::open(&path).unwrap();
        let e = [edit(1, 1, "", "나", Via::Type)];
        assert!(!s.record(&e, None).unwrap().out_of_sync);
        s.will_resend(&e); // 뒤의 일이 실패해 화면에는 실패로 답했다
        s.save("가나", 2).unwrap(); // 그사이 화면이 본문을 저장해도 잊지 않는다
        assert!(s.record(&e, None).unwrap().out_of_sync, "맞춰 달라고 한다");
        assert!(!s.resync("가나").out_of_sync);
        let st = s.record(&[edit(3, 2, "", "다", Via::Type)], None).unwrap();
        assert!(!st.out_of_sync);
        assert_eq!(s.tracker.doc(), "가나다");
    }

    #[test]
    fn drift_is_reported_and_fixed_by_resync() {
        let mut s = session("가나다");
        let st = s
            .record(&[edit(0, 0, "엉뚱", "", Via::Delete)], None)
            .unwrap();
        assert!(st.out_of_sync);
        assert!(!s.resync("나다").out_of_sync);
    }

    #[test]
    fn save_writes_atomically_and_records_hash() {
        let dir = temp_dir("save");
        let file = dir.join("본문.txt");
        std::fs::write(&file, "처음").unwrap();

        let (mut s, text) = Session::open(&file).unwrap();
        assert_eq!(text, "처음");
        s.save("처음과 다음", 1).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "처음과 다음");
        assert!(!dir.join("본문.txt.yeobaek-tmp").exists());
        assert_eq!(s.store().event_count(kind::SAVE).unwrap(), 1);
        assert!(dir.join(".yeobaek/본문.txt.db").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// 쪽 하나를 계속 내주는 작은 서버. 주소를 돌려준다
    fn serve_page(body: String) -> String {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut reader = BufReader::new(stream);
                let mut first = String::new();
                let _ = reader.read_line(&mut first);
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).is_err() || line == "\r\n" || line.is_empty() {
                        break;
                    }
                }
                let ok = first.contains(" /mock ") || first.contains(" /mock-next ");
                let (status, body) = if ok { (200, body.as_str()) } else { (404, "") };
                let resp = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: text/html\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = reader.get_mut().write_all(resp.as_bytes());
            }
        });
        base
    }

    pub(crate) fn type_at_end(s: &mut Session, at: u64, text: &str) {
        let end = s.tracker.doc().encode_utf16().count();
        s.record(&[edit(at, end, "", text, Via::Type)], None)
            .unwrap();
    }

    /// 문단 완성(+3)과 새 키워드 셋(+3)으로 기준(5)을 넘긴 세션. 중간에 한 표현을 썼다 지운다
    fn ready_session() -> Session {
        let mut s = session(&format!(
            "{}\n\n긴 문맥에서 모델은 가운데 정보를 놓친다.",
            "앞에서 이미 써 둔 문단이다. ".repeat(10)
        ));
        let n = s.tracker.doc().encode_utf16().count();
        s.record(
            &[
                edit(1, n, "", "\n", Via::Type),
                edit(2, n + 1, "", "\n", Via::Type),
            ],
            None,
        )
        .unwrap();
        type_at_end(&mut s, 3, "아마 그럴지도 모르는 이야기");
        let phrase = "아마 그럴지도 모르는 이야기";
        let start = s.tracker.doc().encode_utf16().count() - phrase.encode_utf16().count();
        let dels: Vec<Edit> = phrase
            .char_indices()
            .rev()
            .map(|(i, c)| {
                edit(
                    4,
                    start + phrase[..i].encode_utf16().count(),
                    &c.to_string(),
                    "",
                    Via::Delete,
                )
            })
            .collect();
        s.record(&dels, None).unwrap();
        type_at_end(&mut s, 5, "위치 인코딩이 원인이다. 주의 집중 분포를 본다.");
        s
    }

    fn mock_config(auto: &str) -> yeobaek_brain::config::Config {
        let mut c = yeobaek_brain::config::Config::default();
        c.models.chat = "mock/echo".into();
        c.models.auto = auto.into();
        c
    }

    #[test]
    fn new_keywords_are_capped_per_idle() {
        let mut s = session("모델");
        type_at_end(&mut s, 1, " 위치 인코딩 주의 집중 분포 문제");
        let st = s.record(&[], Some(clock(10_000))).unwrap();
        assert_eq!(st.signals, MAX_NEW_KEYWORDS);
        // 다음 멈춤에서 남은 낱말이 다시 나오지 않는다
        assert_eq!(s.record(&[], Some(clock(20_000))).unwrap().signals, 0);
    }

    /// 6단계 기준: 저장 없이 카드가 쌓이고, 매 호출에 기준이 기록되고, 열리지 않는 링크는 0건
    #[test]
    fn full_collect_stores_checked_cards_without_saving() {
        let base = serve_page(format!("<p>{}.</p>", yeobaek_brain::mock::MOCK_QUOTE));
        let mut s = ready_session();
        let st = s.record(&[], Some(clock(10_000))).unwrap();
        assert!(st.weight >= 5.0, "{st:?}");
        assert_eq!(st.cards, Some(vec![]));

        let p = s
            .take_collect(clock(10_000), None)
            .unwrap()
            .expect("보낼 때");
        let sent = serde_json::to_string(&p.packet).unwrap();
        assert!(
            !sent.contains("그럴지도"),
            "지운 표현은 밖으로 나가지 않는다: {sent}"
        );
        assert!(p.packet.recent.iter().any(|r| r.contains("위치 인코딩")));
        assert!(!p.packet.search_terms.is_empty());
        assert_eq!(s.trigger.weight, 0.0);
        assert_eq!(s.store().event_count(kind::TRIGGER).unwrap(), 1);
        assert!(p.reason["signals"]["paragraph_done"] == 1, "{}", p.reason);
        assert!(p.reason["signals"]["new_keyword"].as_u64().unwrap() >= 1);

        let dir = temp_dir("collect");
        let collector = crate::collect::Collector::new(
            mock_config(&format!("mock/{base}")),
            Some(&dir.join("auto-usage.db")),
        );
        let mut also = crate::spent::Tally::default();
        let result = collector.run(&p, "2026-12-19", &mut also);
        let got = s.add_gathered(&p, &result, 11_000).unwrap();
        assert_eq!(got.added, 2);
        assert_eq!(got.dropped, [(DropKind::Known, 1), (DropKind::Unseen, 1)]);

        // 곧 다룰 주제를 위해 찾은 카드는 예측 아래에 접혀 "모은 것"에 없다
        let cards = s.cards().unwrap();
        assert_eq!(cards.len(), 1);
        let pv = s.predictions_view().unwrap();
        assert_eq!(pv.open.len(), 1);
        assert_eq!(pv.open[0].topic, "위치 인코딩");
        assert_eq!(
            pv.open[0].cards[0].sources[0].locator,
            format!("{base}/mock-next")
        );
        // 출처 열기: 저장된 카드의 주소만. 접어 둔 카드도 된다
        let folded = &pv.open[0].cards[0];
        assert_eq!(
            s.source_address(&folded.id, 0).unwrap(),
            folded.sources[0].locator
        );
        assert!(s.source_address(&folded.id, 9).is_err());
        assert!(s.source_address("https://a.example", 0).is_err());
        let due = s.take_predicted_due();
        assert_eq!(due.len(), 1, "서재에서도 찾을 것");
        assert_eq!(due[0].reason["predict"], pv.open[0].id);
        assert_eq!(cards[0].sources[0].locator, format!("{base}/mock"));
        assert!(cards[0].trigger_reason.contains("\"signals\""));
        assert_eq!(s.store().event_count(kind::CARD_ADDED).unwrap(), 2);
        // 앞 카드와 같은 자료(되풀이한 문장이 짧아 차단 함수는 지났다)와 지어낸 주소(출처 확인)
        assert_eq!(s.store().event_count(kind::BLOCKED).unwrap(), 2);
        assert_eq!(s.store().event_count(kind::SAVE).unwrap(), 0);
        assert_eq!(collector.used_on("2026-12-19").searches, 1);
        // 글마다 든 양을 세는 쪽에도 똑같이 알린다
        assert_eq!(also.searches(), 1);

        // 치운 카드는 두뇌에 보내지 않고, 접어 둔 예측에서도 빠지고, 저절로 추천할 까닭이 되지 않는다
        let sends = |s: &Session| {
            let items = s.context(None, clock(11_500)).unwrap();
            items.iter().any(|(i, _)| i.key == "cards")
        };
        assert!(sends(&s));
        let both = [cards[0].id.clone(), pv.open[0].cards[0].id.clone()];
        for id in &both {
            s.set_card_off(id, true, 11_500).unwrap();
        }
        assert!(!sends(&s));
        assert!(s.predictions_view().unwrap().open[0].cards.is_empty());
        assert!(
            s.cards()
                .unwrap()
                .iter()
                .all(|c| c.status == CardStatus::Bad)
        );
        assert_eq!(s.cards().unwrap().len(), 2, "화면은 치운 것도 받는다");
        assert_eq!(s.gathered_count().unwrap(), 1);
        assert!(s.set_card_off("없음", true, 11_500).is_err());
        assert_eq!(s.store().event_count(kind::CARD_OFF).unwrap(), 2);

        // 같은 자료는 치웠어도 다시 쌓지 않는다. 같은 주제는 다시 예측하지 않는다
        let got = s.add_gathered(&p, &result, 12_000).unwrap();
        assert_eq!(got.added, 0);
        for id in &both {
            s.set_card_off(id, false, 12_500).unwrap();
        }
        assert!(sends(&s));
        assert_eq!(s.predictions_view().unwrap().open[0].cards.len(), 1);
        assert_eq!(got.dropped, [(DropKind::Known, 3), (DropKind::Unseen, 1)]);
        assert_eq!(s.cards().unwrap().len(), 1);
        assert_eq!(s.store().predictions().unwrap().len(), 1);
        assert!(s.take_predicted_due().is_empty());

        // 예측한 때 있던 문단("위치 인코딩이 원인이다")은 세지 않고, 새 문단에서 그 주제를 쓰면 적중.
        // 접어 둔 카드가 "모은 것"으로 나온다
        type_at_end(&mut s, 20_000, "\n\n다음은 위치 인코딩의 거리 감쇠를 본다.");
        let st = s.record(&[], Some(clock(30_000))).unwrap();
        assert_eq!(st.cards.unwrap().len(), 2);
        let pv = st.predictions.unwrap();
        assert!(pv.open.is_empty());
        assert_eq!((pv.hits, pv.missed), (1, 0));
        assert!(pv.recent[0].hit);
        assert_eq!(s.store().event_count(kind::PREDICTION_HIT).unwrap(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// 열리지 않은 쪽 둘과 숫자 하나: 많은 까닭이 앞에 온다
    #[test]
    fn dropped_reasons_are_counted_most_first() {
        use yeobaek_brain::{Dropped, SourceFailure};
        let mut s = ready_session();
        s.record(&[], Some(clock(10_000))).unwrap();
        let p = s.take_collect(clock(10_000), None).unwrap().unwrap();
        let card = |url: &str, why: Dropped| {
            let source = yeobaek_brain::SourceDraft {
                title: "자료".into(),
                url: url.into(),
                quote: "구절".into(),
            };
            let draft = yeobaek_brain::CardDraft {
                kind: CardKind::Evidence,
                about: "자료".into(),
                summary: "요약".into(),
                sources: vec![source],
                next: None,
            };
            (draft, why)
        };
        let closed = |url: &str| {
            let why = "링크가 열리지 않습니다 (HTTP 403)".into();
            let failures = vec![SourceFailure {
                url: url.into(),
                why,
            }];
            card(url, Dropped::NoSource { failures })
        };
        let missing = vec!["35".to_string()];
        let answer = Gathered {
            dropped: vec![
                closed("https://a.example"),
                card("https://b.example", Dropped::Numbers { missing }),
                closed("https://c.example"),
            ],
            ..Default::default()
        };
        let routed = Routed {
            answer,
            brain: "mock".into(),
            model: "echo".into(),
        };
        let got = s.add_gathered(&p, &Ok(routed), 11_000).unwrap();
        assert_eq!(got.added, 0);
        assert_eq!(got.dropped, [(DropKind::Closed, 2), (DropKind::Numbers, 1)]);
    }

    #[test]
    fn held_trigger_is_recorded_once_and_keeps_weight() {
        let mut s = ready_session();
        s.record(&[], Some(clock(10_000))).unwrap();
        let w = s.trigger.weight;
        assert!(
            s.take_collect(clock(10_000), Some("busy".into()))
                .unwrap()
                .is_none()
        );
        assert_eq!(s.trigger.weight, w);
        assert!(
            s.take_collect(clock(11_000), Some("busy".into()))
                .unwrap()
                .is_none()
        );
        assert_eq!(s.store().event_count(kind::TRIGGER).unwrap(), 1);
        // 대기 시간이 지나고 막는 이유가 없으면 보낸다
        assert!(s.take_collect(clock(60_000), None).unwrap().is_some());
    }

    #[test]
    fn failed_collect_is_recorded_and_stops_auto_collection() {
        let mut s = ready_session();
        s.record(&[], Some(clock(10_000))).unwrap();
        let p = s.take_collect(clock(10_000), None).unwrap().unwrap();
        let dir = temp_dir("stopped");
        let collector =
            crate::collect::Collector::new(mock_config("nowhere/x"), Some(&dir.join("u.db")));
        let result = collector.run(&p, "2026-12-19", &mut yeobaek_brain::proxy::NoUsage);
        assert!(result.is_err());
        assert_eq!(
            s.add_gathered(&p, &result, 11_000).unwrap(),
            GatherCount::default()
        );
        assert_eq!(s.store().event_count(kind::COLLECT_FAILED).unwrap(), 1);
        assert!(
            collector
                .hold(crate::collect::Job::Collect, "2026-12-19")
                .unwrap()
                .starts_with("stopped")
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn collector_holds_when_busy_or_over_budget() {
        use crate::collect::Job;
        let base = serve_page(format!("<p>{}.</p>", yeobaek_brain::mock::MOCK_QUOTE));
        let dir = temp_dir("budget");
        let mut config = mock_config(&format!("mock/{base}"));
        config.budget.auto_searches_per_day = 1;
        let collector = crate::collect::Collector::new(config, Some(&dir.join("u.db")));
        let day = "2026-12-19";
        assert_eq!(collector.hold(Job::Collect, day), None);
        assert!(collector.start(Job::Collect));
        assert_eq!(collector.hold(Job::Collect, day).as_deref(), Some("busy"));
        assert!(!collector.start(Job::Collect));
        collector.finish(Job::Collect);

        let mut s = ready_session();
        s.record(&[], Some(clock(10_000))).unwrap();
        let p = s.take_collect(clock(10_000), None).unwrap().unwrap();
        // 하나가 돈다고 다른 일이 막히지는 않는다
        assert!(collector.start(Job::Collect));
        assert_eq!(collector.hold(Job::Review, day), None);
        assert_eq!(collector.hold(Job::Suggest, day), None);
        collector
            .run(&p, day, &mut yeobaek_brain::proxy::NoUsage)
            .unwrap();
        // 하지만 수집이 도는 동안에도 하루 한도는 모두에게 걸린다
        for job in [Job::Review, Job::Suggest] {
            assert_eq!(collector.hold(job, day).as_deref(), Some("over_budget"));
        }
        collector.finish(Job::Collect);
        assert_eq!(
            collector.hold(Job::Collect, day).as_deref(),
            Some("over_budget")
        );
        assert_eq!(
            collector.hold(Job::Collect, "2026-12-20"),
            None,
            "다음 날에는 다시 보낸다"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// 지난 수집 뒤 새로 쓴 글이 적으면 무게가 차도 보내지 않는다. 목적을 고쳤으면 보낸다
    #[test]
    fn collect_waits_for_new_text() {
        use yeobaek_core::trigger::Gate;
        let mut s = ready_session();
        s.record(&[], Some(clock(10_000))).unwrap();
        assert!(s.take_collect(clock(10_000), None).unwrap().is_some());
        type_at_end(&mut s, 20_000, " 거리 감쇠, 회전 행렬, 합성곱을 견준다.");
        s.trigger.add(5.0);
        let st = s.record(&[], Some(clock(90_000))).unwrap();
        assert_eq!(st.now.unwrap().next.waiting_on, vec![Gate::Text]);
        assert!(s.take_collect(clock(90_000), None).unwrap().is_none());

        s.trigger.purpose_edited = true;
        assert!(s.take_collect(clock(90_000), None).unwrap().is_some());

        // AI가 쓴 글은 세지 않는다
        s.trigger.add(5.0);
        let at = s.tracker.doc().encode_utf16().count();
        let ai = "기계가 쓴 글이다. ".repeat(30);
        s.previews.insert(1, ai.clone());
        let ai = Edit {
            make: Some(1),
            ..edit(100_000, at, "", &ai, Via::AiWrite)
        };
        s.record(&[ai], None).unwrap();
        let before = s.trigger.chars;
        s.record(&[], Some(clock(180_000))).unwrap();
        assert_eq!(s.trigger.chars, before);

        type_at_end(&mut s, 190_000, &"사람이 더 쓴 글이다. ".repeat(20));
        s.record(&[], Some(clock(280_000))).unwrap();
        assert!(s.take_collect(clock(280_000), None).unwrap().is_some());
    }

    /// 수집에 보내는 문장은 지금 머무는 문단의, 본문에 있는, 사람이 쓴 문장이다
    #[test]
    fn collect_sends_only_sentences_of_the_paragraph_being_written() {
        let mut s = session("");
        let focus = |s: &mut Session, at| {
            s.record(&[], Some(clock(at))).unwrap();
            let now = s.now(clock(at)).unwrap();
            s.here_sentences(&now)
        };
        assert!(focus(&mut s, 1).is_empty(), "아직 쓴 것이 없다");

        // 첫 문단에서 민감한 문장을 썼다 지웠다
        let secret = "박 과장이 아프다고 들었다.";
        type_at_end(&mut s, 10, &format!("사람이 줄었다. {secret}"));
        let at = "사람이 줄었다. ".encode_utf16().count();
        s.record(&[edit(20, at, secret, "", Via::Delete)], None)
            .unwrap();
        type_at_end(&mut s, 30, "일정이 밀렸다.");
        assert_eq!(focus(&mut s, 5_000), vec!["일정이 밀렸다."]);

        // 막 다음 줄로 넘어갔다: 아직 위 문단이다
        type_at_end(&mut s, 6_000, "\n\n");
        assert_eq!(focus(&mut s, 11_000), vec!["일정이 밀렸다."]);

        // 다음 문단을 쓰면 앞 문단의 망설임은 보내지 않는다
        type_at_end(&mut s, 12_000, "새 문단이다. 여기서 다른 이야기를");
        assert_eq!(focus(&mut s, 17_000), vec!["여기서 다른 이야기를"]);

        // AI가 넣은 글이 마지막이면 그 문장은 보내지 않는다
        let n = s.tracker.doc().encode_utf16().count();
        s.previews.insert(1, "기계가 쓴 문장이다.".into());
        let ai = Edit {
            make: Some(1),
            ..edit(18_000, n, "", "\n\n기계가 쓴 문장이다.", Via::AiWrite)
        };
        s.record(&[ai], None).unwrap();
        assert!(focus(&mut s, 23_000).is_empty());
        let now = s.now(clock(23_000)).unwrap();
        assert!(!s.anchor(&now).contains("기계"), "{}", s.anchor(&now));
    }
}
