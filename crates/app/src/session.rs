//! 열린 글 하나. 편집을 받아 기록하고, 신호를 모으고, 저장한다.
//! Tauri를 모르는 코드라서 창 없이 시험한다.

use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::json;
use yeobaek_core::edit::{Edit, Tracker, Via};
use yeobaek_core::signal::{Signal, Weights};
use yeobaek_core::text::char_len;
use yeobaek_core::trigger::TriggerState;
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
}

pub struct Session {
    path: PathBuf,
    store: Store,
    tracker: Tracker,
    trigger: TriggerState,
    weights: Weights,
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
        Ok((Self::with_store(path, store, &text), text))
    }

    pub fn with_store(path: &Path, store: Store, text: &str) -> Self {
        let weights = Weights::default();
        Self {
            path: path.to_path_buf(),
            store,
            tracker: Tracker::new(text, weights),
            trigger: TriggerState::default(),
            weights,
            out_of_sync: false,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 편집을 기록하고 신호를 모은다. `idle_at`이 있으면 입력이 멈춘 것으로 보고 지우기 구간을 닫는다
    pub fn record(&mut self, edits: &[Edit], idle_at: Option<u64>) -> Result<Status, String> {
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
        if let Some(at) = idle_at {
            signals.extend(self.tracker.idle().into_iter().map(|s| (at, s)));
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
        Ok(self.status(count))
    }

    /// 편집기 본문으로 사본을 맞춘다
    pub fn resync(&mut self, text: &str) -> Status {
        self.tracker.resync(text);
        self.out_of_sync = false;
        self.status(0)
    }

    /// 저장한다. 임시 파일에 쓰고 바꿔 끼워서, 중간에 꺼져도 원래 글이 남는다
    pub fn save(&mut self, text: &str, at_ms: u64) -> Result<Status, String> {
        let tmp = self.path.with_extension("yeobaek-tmp");
        std::fs::write(&tmp, text).map_err(|e| format!("저장하지 못했습니다: {e}"))?;
        std::fs::rename(&tmp, &self.path).map_err(|e| format!("저장하지 못했습니다: {e}"))?;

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
        }
    }

    #[cfg(test)]
    fn store(&self) -> &Store {
        &self.store
    }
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
        )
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
        let st = s.record(&[], Some(5_000)).unwrap();
        assert_eq!(st.signals, 1);
        assert_eq!(st.weight, 1.5);
        assert_eq!(s.store().event_count(kind::SIGNAL).unwrap(), 1);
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
        let dir = std::env::temp_dir().join(format!("yeobaek-save-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("본문.txt");
        std::fs::write(&file, "처음").unwrap();

        let (mut s, text) = Session::open(&file).unwrap();
        assert_eq!(text, "처음");
        s.save("처음과 다음", 1).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "처음과 다음");
        assert!(!file.with_extension("yeobaek-tmp").exists());
        assert_eq!(s.store().event_count(kind::SAVE).unwrap(), 1);
        assert!(dir.join(".yeobaek/본문.txt.db").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
