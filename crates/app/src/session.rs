//! 열린 글 하나. 편집을 받아 기록하고, 신호를 모으고, 저장한다. 목적 파일도 여기서 읽고 쓴다.
//! Tauri를 모르는 코드라서 창 없이 시험한다. 시계는 인자([`Clock`])로 받는다.

use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::json;
use yeobaek_core::edit::{Edit, Tracker, Via};
use yeobaek_core::now::{self, Now};
use yeobaek_core::purpose::{self, Purpose, PurposeKind};
use yeobaek_core::signal::{Signal, Weights};
use yeobaek_core::text::char_len;
use yeobaek_core::trigger::{self, TriggerConfig, TriggerState};
use yeobaek_store::{Store, kind};

/// 화면에 돌려주는 상태. 패널(5단계)이 이것을 그린다
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Status {
    /// 지난 호출 뒤 쌓인 신호 무게
    pub weight: f32,
    /// 이번에 나온 신호 수
    pub signals: usize,
    /// 편집기와 사본이 어긋났다. 화면은 본문 전체로 `resync`를 불러야 한다
    pub out_of_sync: bool,
    /// 패널 "지금". 입력이 멈췄을 때만 채운다(타이핑 중에는 패널을 바꾸지 않는다)
    pub now: Option<Now>,
}

/// 지금 시각과 오늘이 시작된 시각(사용자 시간대). 화면 쪽(lib.rs)이 정해서 넘긴다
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
    store: Store,
    tracker: Tracker,
    trigger: TriggerState,
    trigger_cfg: TriggerConfig,
    weights: Weights,
    purpose: Purpose,
    out_of_sync: bool,
}

impl Session {
    /// 글을 연다. 기록은 글 옆 `.yeobaek/<파일>.db`
    pub fn open(path: &Path) -> Result<(Self, String), String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("글을 읽지 못했습니다 ({}): {e}", path.display()))?;
        let db = db_path(path)?;
        if let Some(dir) = db.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let store = Store::open(&db).map_err(|e| format!("기록을 열지 못했습니다: {e}"))?;
        let purpose_raw = std::fs::read_to_string(purpose_path(path)).unwrap_or_default();
        // 앱 밖에서 고친 목적도 버전으로 남긴다
        if !purpose_raw.is_empty() {
            store
                .add_purpose_version(now_ms(), &purpose_raw)
                .map_err(|e| format!("기록하지 못했습니다: {e}"))?;
        }
        Ok((Self::with_store(path, store, &text, &purpose_raw), text))
    }

    pub fn with_store(path: &Path, store: Store, text: &str, purpose_raw: &str) -> Self {
        let weights = Weights::default();
        Self {
            path: path.to_path_buf(),
            store,
            tracker: Tracker::new(text, weights),
            trigger: TriggerState::default(),
            trigger_cfg: TriggerConfig::default(),
            weights,
            purpose: Purpose::parse(purpose_raw),
            out_of_sync: false,
        }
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
        Ok(now::compute(&now::Input {
            doc: self.tracker.doc(),
            purpose: &self.purpose,
            hesitations: self.tracker.hesitations(),
            typed_today,
            decision: &decision,
            threshold: self.trigger_cfg.threshold,
        }))
    }

    pub fn purpose_view(&self) -> Result<PurposeView, String> {
        let kind = if self.purpose.raw.is_empty() {
            PurposeKind::Paper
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
        let raw = purpose::render(kind, values);
        write_atomically(&purpose_path(&self.path), &raw)?;
        let changed = self
            .store
            .add_purpose_version(clock.now_ms, &raw)
            .map_err(|e| format!("기록하지 못했습니다: {e}"))?
            .is_some();
        self.purpose = Purpose::parse(&raw);
        let mut signals = 0;
        if changed {
            let s = Signal::PurposeEdited;
            let w = self.weights.weight(&s);
            self.trigger.add(w);
            self.store
                .append_event(
                    clock.now_ms,
                    kind::SIGNAL,
                    &json!({ "signal": s, "weight": w }).to_string(),
                )
                .map_err(|e| format!("기록하지 못했습니다: {e}"))?;
            signals = 1;
        }
        let mut status = self.status(signals);
        status.now = Some(self.now(clock)?);
        Ok((self.purpose_view()?, status))
    }

    /// 편집을 기록하고 신호를 모은다. `idle`이 있으면 입력이 멈춘 것으로 보고
    /// 지우기 구간을 닫고 "지금"을 계산해 돌려준다
    pub fn record(&mut self, edits: &[Edit], idle: Option<Clock>) -> Result<Status, String> {
        let mut rows: Vec<(u64, &str, String)> = Vec::new();
        let mut signals: Vec<(u64, Signal)> = Vec::new();

        for e in edits {
            let k = if e.via == Via::Paste {
                kind::PASTE
            } else {
                kind::EDIT
            };
            let data = json!({ "pos": e.pos, "del": e.deleted, "ins": e.inserted, "via": e.via });
            rows.push((e.at_ms, k, data.to_string()));
            self.trigger.input(e.at_ms);
            if self.out_of_sync {
                continue; // 다시 맞출 때까지 기록만 한다
            }
            match self.tracker.apply(e) {
                Ok(s) => signals.extend(s.into_iter().map(|s| (e.at_ms, s))),
                Err(_) => self.out_of_sync = true,
            }
        }
        if let Some(c) = idle {
            signals.extend(self.tracker.idle().into_iter().map(|s| (c.now_ms, s)));
        }

        let count = signals.len();
        for (at, s) in signals {
            let w = self.weights.weight(&s);
            self.trigger.add(w);
            let k = if s == Signal::ParagraphDone {
                kind::PARAGRAPH_DONE
            } else {
                kind::SIGNAL
            };
            rows.push((at, k, json!({ "signal": s, "weight": w }).to_string()));
        }
        self.store
            .append_events(rows)
            .map_err(|e| format!("기록하지 못했습니다: {e}"))?;
        let mut status = self.status(count);
        if let Some(c) = idle {
            status.now = Some(self.now(c)?);
        }
        Ok(status)
    }

    /// 편집기 본문으로 사본을 맞춘다
    pub fn resync(&mut self, text: &str) -> Status {
        self.tracker.resync(text);
        self.out_of_sync = false;
        self.status(0)
    }

    /// 저장한다. 임시 파일에 쓰고 바꿔 끼워서, 중간에 꺼져도 원래 글이 남는다
    pub fn save(&mut self, text: &str, at_ms: u64) -> Result<Status, String> {
        write_atomically(&self.path, text)?;

        let drifted = self.tracker.resync(text) || self.out_of_sync;
        self.out_of_sync = false;
        let data = json!({
            "hash": blake3::hash(text.as_bytes()).to_hex().to_string(),
            "chars": char_len(text),
            "drifted": drifted,
        });
        self.store
            .append_event(at_ms, kind::SAVE, &data.to_string())
            .map_err(|e| format!("기록하지 못했습니다: {e}"))?;
        Ok(self.status(0))
    }

    fn status(&self, signals: usize) -> Status {
        Status {
            weight: self.trigger.weight,
            signals,
            out_of_sync: self.out_of_sync,
            now: None,
        }
    }

    #[cfg(test)]
    fn store(&self) -> &Store {
        &self.store
    }
}

/// 임시 파일에 쓰고 바꿔 끼운다. 중간에 꺼져도 원래 파일이 남는다
fn write_atomically(path: &Path, text: &str) -> Result<(), String> {
    let mut tmp = path.as_os_str().to_os_string();
    tmp.push(".yeobaek-tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, text).map_err(|e| format!("저장하지 못했습니다: {e}"))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("저장하지 못했습니다: {e}"))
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
    Ok(file.with_file_name(".yeobaek").join(db))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(text: &str) -> Session {
        Session::with_store(
            Path::new("/없음/본문.txt"),
            Store::open_in_memory().unwrap(),
            text,
            "",
        )
    }

    fn clock(now_ms: u64) -> Clock {
        Clock {
            now_ms,
            day_start_ms: 0,
        }
    }

    fn edit(at: u64, pos: usize, del: &str, ins: &str, via: Via) -> Edit {
        Edit {
            at_ms: at,
            pos,
            deleted: del.into(),
            inserted: ins.into(),
            via,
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
        assert_eq!(s.purpose_view().unwrap().kind, PurposeKind::Paper);

        let values = vec![(
            "한 문장으로".to_string(),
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
                .any(|(n, val)| n == "한 문장으로" && val == "위치 인코딩이 원인이다")
        );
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
        assert_eq!(v["kind"], "paper");
        assert_eq!(v["fields"][0][0], "누가 읽나");
        assert_eq!(v["fields"][0][1], "");
        assert_eq!(v["layouts"]["essay"][6], "계기");
        assert!(v["version"].is_number());

        // 화면이 보내는 목적 저장 인자
        let kind: PurposeKind = serde_json::from_str(r#""essay""#).unwrap();
        assert_eq!(kind, PurposeKind::Essay);
        let fields: Vec<(String, String)> =
            serde_json::from_str(r#"[["계기","오래된 질문"]]"#).unwrap();
        assert_eq!(fields[0].1, "오래된 질문");
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("yeobaek-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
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
}
