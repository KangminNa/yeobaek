//! 잃은 글 되살리기: 앱이 갑자기 꺼지거나 저장하지 못하고 떠났을 때, 기록에 남은 편집으로 그때의 글을 만든다.
//!
//! 글을 열 때마다 기준([`kind::BASE`])을 남기고, 저장([`kind::SAVE`])도 기준이다. 다시 열 때 마지막 기준 뒤의 편집을
//! 기준 글에 이어 붙여 파일과 견준다. 다르면 그 글을 먼저 기록([`kind::LOST`])과 옛 판 폴더에 남기고, 사용자에게 묻는다.
//! 저절로 되살리지는 않는다. 되살릴 때도 지금 글을 옛 판으로 남긴 다음에만 바꾼다.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use yeobaek_core::edit::{Edit, Tracker, Via};
use yeobaek_core::provenance::{Provenance, Span};
use yeobaek_store::{EventRow, kind};

use crate::session::{Session, doc_hash, err, write_atomically, write_version};

/// 본문을 바꾸는 이벤트
const EDITS: &[&str] = &[
    kind::EDIT,
    kind::PASTE,
    kind::AI_INSERT,
    kind::AI_REPLACE,
    kind::AI_UNVERIFIED,
    kind::BLOCK_INSERT,
];

/// 되살릴 수 있는 글(`lost` 이벤트의 내용)
#[derive(Serialize, Deserialize)]
struct Lost {
    text: String,
    /// 그때의 작성 출처. 되살린 AI 글이 사람 글로 바뀌지 않게
    spans: Vec<Span>,
    /// 마지막으로 친 때
    at_ms: u64,
    /// 마지막으로 치던 자리(UTF-16)
    cursor: usize,
    /// 옛 판 폴더에 남긴 파일 이름. 남기지 못했으면 없다
    file: Option<String>,
}

/// 화면에 보일 것
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LostView {
    pub at_ms: u64,
    /// 지금 글과 다른 가운데: 잃은 글의 것
    pub lost: String,
    /// 지금 글의 그 자리
    pub here: String,
    pub file: Option<String>,
}

impl Session {
    /// 여기서부터 이 글 위에 편집이 쌓인다고 적는다. 글은 기록에 이미 있으면(저장한 글) 해시만 적는다.
    /// `unsaved`면 이 글 자체가 아직 파일에 없다
    pub(crate) fn mark_base(&self, text: &str, unsaved: bool, at_ms: u64) -> Result<(), String> {
        let hash = doc_hash(text);
        let saved = self.store.saved_spans().map_err(err)?;
        let known = saved.is_some_and(|s| s.hash == hash);
        let mut data = json!({ "hash": hash, "unsaved": unsaved });
        if !known {
            data["text"] = json!(text);
        }
        self.store
            .append_event(at_ms, kind::BASE, &data.to_string())
            .map_err(err)?;
        Ok(())
    }

    /// 글을 연 직후: 저장하지 못한 편집이 기록에 있으면 그때의 글을 남겨 둔다. `file`은 지금 파일의 글
    pub(crate) fn keep_lost(&self, file: &str, at_ms: u64) -> Result<(), String> {
        let Some(mut lost) = self.find_lost(file)? else {
            return Ok(());
        };
        // 되살리지 않아도, 묻는 줄을 지나쳐도 파일로 남는다
        match write_version(self.path(), lost.text.as_bytes(), lost.at_ms) {
            Ok(p) => lost.file = p.file_name().map(|n| n.to_string_lossy().into_owned()),
            Err(e) => eprintln!("잃은 글을 옛 판으로 남기지 못했습니다: {e}"),
        }
        let data = serde_json::to_string(&lost).map_err(|e| e.to_string())?;
        self.store
            .append_event(at_ms, kind::LOST, &data)
            .map_err(err)?;
        Ok(())
    }

    fn find_lost(&self, file: &str) -> Result<Option<Lost>, String> {
        let marks = [kind::SAVE, kind::BASE];
        let Some(mark) = self.store.recent_events(&marks, 1).map_err(err)?.pop() else {
            return Ok(None);
        };
        let base: Value = serde_json::from_str(&mark.data).unwrap_or_default();
        let edits: Vec<Edit> = self
            .store
            .events_after(mark.id, EDITS)
            .map_err(err)?
            .iter()
            .filter_map(edit_of)
            .collect();
        let unsaved = base["unsaved"] == true;
        if edits.is_empty() && !unsaved {
            return Ok(None);
        }
        let Some(text) = self.base_text(&mark, &base, file)? else {
            return Ok(None);
        };
        let mut prov = self
            .provenance_for(&text)?
            .unwrap_or_else(|| Provenance::unknown(&text));
        let mut copy = Tracker::new(text.as_str(), Default::default());
        let mut last = (mark.at, copy.doc().encode_utf16().count());
        for e in &edits {
            // 이어지지 않으면 거기까지만 되살린다
            let before = copy.doc().to_string();
            if copy.apply_as(e, false).is_err() {
                break;
            }
            if prov
                .apply(e.pos, &e.deleted, &e.inserted, self.origin_of(e).1)
                .is_err()
            {
                prov = Provenance::unknown(&before);
                prov.resync(&before, copy.doc());
            }
            last = (e.at_ms, e.pos + e.inserted.encode_utf16().count());
        }
        let doc = copy.doc();
        // 썼다가 도로 지운 것, 이미 파일에 있는 것은 잃은 것이 아니다
        if doc == file || (doc == text && !unsaved) {
            return Ok(None);
        }
        Ok(Some(Lost {
            text: doc.to_string(),
            spans: prov.spans(),
            at_ms: last.0,
            cursor: last.1,
            file: None,
        }))
    }

    /// 기준이 된 글: 기준에 적힌 것, 지금 파일, 마지막으로 저장한 것 가운데 해시가 맞는 것
    fn base_text(
        &self,
        mark: &EventRow,
        base: &Value,
        file: &str,
    ) -> Result<Option<String>, String> {
        if let Some(t) = base["text"].as_str() {
            return Ok(Some(t.into()));
        }
        let Some(hash) = base["hash"].as_str() else {
            return Ok(None);
        };
        if doc_hash(file) == hash {
            return Ok(Some(file.into()));
        }
        // 기준을 남기기 전의 기록은 밖에서 고친 글 위에 쓴 것인지 알 수 없다
        if mark.kind == kind::SAVE && self.store.event_count(kind::BASE).map_err(err)? == 0 {
            return Ok(None);
        }
        let saved = self.store.saved_spans().map_err(err)?;
        Ok(saved.filter(|s| s.hash == hash).map(|s| s.text))
    }

    /// 아직 되살릴지 정하지 않은 글과 그 이벤트 번호
    fn pending_lost(&self) -> Result<Option<(i64, Lost)>, String> {
        let Some(e) = self
            .store
            .recent_events(&[kind::LOST], 1)
            .map_err(err)?
            .pop()
        else {
            return Ok(None);
        };
        let done = self
            .store
            .event_by(kind::LOST_DONE, "lost", e.id)
            .map_err(err)?;
        if done.is_some() {
            return Ok(None);
        }
        let lost: Lost = serde_json::from_str(&e.data)
            .map_err(|e| format!("잃은 글의 기록을 읽지 못했습니다: {e}"))?;
        Ok((lost.text != self.tracker.doc()).then_some((e.id, lost)))
    }

    pub fn lost_view(&self) -> Result<Option<LostView>, String> {
        Ok(self.pending_lost()?.map(|(_, l)| {
            let (lost, here) = differing(&l.text, self.tracker.doc());
            LostView {
                at_ms: l.at_ms,
                lost: lost.into(),
                here: here.into(),
                file: l.file,
            }
        }))
    }

    /// 잃은 글로 바꿔 저장한다. 지금 글을 옛 판으로 남기지 못하면 아무것도 바꾸지 않는다.
    /// 커서를 둘 자리(마지막으로 치던 곳)를 돌려준다
    pub fn restore_lost(&mut self, at_ms: u64) -> Result<usize, String> {
        let (id, lost) = self
            .pending_lost()?
            .ok_or("되살릴 글이 없습니다. 이미 지금 글과 같습니다")?;
        self.save_own_copy(at_ms)?;
        let prov = Provenance::from_spans(&lost.spans, &lost.text)
            .unwrap_or_else(|| Provenance::unknown(&lost.text));
        let now = std::fs::read(self.path())
            .map_err(|e| format!("지금 글을 읽지 못해 되살리지 않았습니다: {e}"))?;
        if !now.is_empty() {
            write_version(self.path(), &now, at_ms)
                .map_err(|e| format!("지금 글을 옛 판으로 남기지 못해 되살리지 않았습니다: {e}"))?;
        }
        write_atomically(self.path(), &lost.text)?;
        self.replaced(&lost.text, prov, at_ms);
        self.settle_lost(id, true, at_ms)?;
        Ok(lost.cursor)
    }

    /// 되살리지 않는다. 다시 묻지 않지만 옛 판 폴더의 글은 남는다
    pub fn drop_lost(&mut self, at_ms: u64) -> Result<(), String> {
        match self.pending_lost()? {
            Some((id, _)) => self.settle_lost(id, false, at_ms),
            None => Ok(()),
        }
    }

    fn settle_lost(&self, id: i64, restored: bool, at_ms: u64) -> Result<(), String> {
        let data = json!({ "lost": id, "restored": restored });
        self.store
            .append_event(at_ms, kind::LOST_DONE, &data.to_string())
            .map_err(err)?;
        Ok(())
    }
}

fn edit_of(e: &EventRow) -> Option<Edit> {
    let v: Value = serde_json::from_str(&e.data).ok()?;
    Some(Edit {
        at_ms: e.at,
        pos: v["pos"].as_u64()? as usize,
        deleted: v["del"].as_str()?.into(),
        inserted: v["ins"].as_str()?.into(),
        via: serde_json::from_value::<Via>(v["via"].clone()).ok()?,
        make: v["make"].as_i64(),
    })
}

/// 두 글에서 서로 다른 가운데(앞뒤로 같은 글을 뺀 것)
fn differing<'a>(a: &'a str, b: &'a str) -> (&'a str, &'a str) {
    let same = |x: &mut dyn Iterator<Item = (char, char)>| -> usize {
        x.take_while(|(p, q)| p == q)
            .map(|(p, _)| p.len_utf8())
            .sum()
    };
    let front = same(&mut a.chars().zip(b.chars()));
    let (a, b) = (&a[front..], &b[front..]);
    let back = same(&mut a.chars().rev().zip(b.chars().rev()));
    (&a[..a.len() - back], &b[..b.len() - back])
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::session::tests::{edit, temp_dir};

    fn doc(name: &str, text: &str) -> PathBuf {
        let path = temp_dir(&format!("lost-{name}")).join("본문.txt");
        std::fs::write(&path, text).unwrap();
        path
    }
    fn open(path: &Path) -> Session {
        Session::open(path).unwrap().0
    }
    /// 글 끝에 친다. 저장하지 않는다
    fn type_at_end(s: &mut Session, at: u64, text: &str) {
        let n = s.tracker.doc().encode_utf16().count();
        s.record(&[edit(at, n, "", text, Via::Type)], None).unwrap();
    }
    fn read(p: &Path) -> String {
        std::fs::read_to_string(p).unwrap()
    }
    fn versions(p: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(p.with_file_name(".yeobaek").join("판"))
            .map(|d| d.flatten().map(|e| read(&e.path())).collect())
            .unwrap_or_default();
        v.sort();
        v
    }
    fn end(p: &Path) {
        std::fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }

    #[test]
    fn writing_after_the_last_save_comes_back_after_a_crash() {
        let p = doc("crash", "서론😀.");
        let mut s = open(&p);
        assert!(s.lost_view().unwrap().is_none());
        type_at_end(&mut s, 10, " 저장한 글.");
        let saved = s.tracker.doc().to_string();
        s.save(&saved, 20).unwrap();
        type_at_end(&mut s, 30, " 잃은 글.");
        drop(s); // 저장하지 못하고 꺼졌다

        let s = open(&p);
        let v = s.lost_view().unwrap().unwrap();
        assert_eq!(
            (v.at_ms, v.lost.as_str(), v.here.as_str()),
            (30, " 잃은 글.", "")
        );
        assert!(
            versions(&p).contains(&"서론😀. 저장한 글. 잃은 글.".to_string()),
            "묻기 전에 파일로 남긴다"
        );
        assert_eq!(read(&p), saved, "저절로 바꾸지 않는다");
        drop(s);

        // 정하지 않고 껐다 켜도 다시 묻는다. 그사이 더 쓴 글은 되살릴 때 옛 판으로 남는다
        let mut s = open(&p);
        type_at_end(&mut s, 50, " 새로 쓴 글.");
        let at = s.restore_lost(60).unwrap();
        assert_eq!(read(&p), "서론😀. 저장한 글. 잃은 글.");
        assert_eq!(at, read(&p).encode_utf16().count());
        assert_eq!(s.tracker.doc(), read(&p));
        assert!(versions(&p).contains(&"서론😀. 저장한 글. 새로 쓴 글.".to_string()));
        assert!(s.lost_view().unwrap().is_none());
        assert!(s.restore_lost(70).is_err());
        drop(s);
        assert!(
            open(&p).lost_view().unwrap().is_none(),
            "되살린 뒤에는 묻지 않는다"
        );
        end(&p);
    }

    #[test]
    fn a_doc_that_was_never_saved_comes_back_too_and_can_be_dropped() {
        let p = doc("never", "");
        let mut s = open(&p);
        type_at_end(&mut s, 10, "처음 쓴 글.");
        drop(s);
        let mut s = open(&p);
        assert_eq!(s.lost_view().unwrap().unwrap().lost, "처음 쓴 글.");
        s.drop_lost(20).unwrap();
        drop(s);
        let s = open(&p);
        assert!(s.lost_view().unwrap().is_none());
        assert_eq!(
            (read(&p).as_str(), versions(&p)),
            ("", vec!["처음 쓴 글.".to_string()])
        );
        end(&p);
    }

    #[test]
    fn nothing_is_offered_when_nothing_was_lost() {
        let p = doc("none", "글.");
        // 저장하고 닫음, 썼다가 도로 지움, 저장 뒤 밖에서 고침
        let mut s = open(&p);
        type_at_end(&mut s, 10, " 더.");
        s.leave(20).unwrap();
        drop(s);
        let mut s = open(&p);
        assert!(s.lost_view().unwrap().is_none());
        type_at_end(&mut s, 30, "x");
        let n = s.tracker.doc().encode_utf16().count();
        s.record(&[edit(31, n - 1, "x", "", Via::Delete)], None)
            .unwrap();
        drop(s);
        std::fs::write(&p, "밖에서 고친 글.").unwrap();
        assert!(open(&p).lost_view().unwrap().is_none());
        // 파일에는 썼는데 저장했다는 기록을 남기기 전에 꺼짐
        let mut s = open(&p);
        type_at_end(&mut s, 40, " 끝.");
        std::fs::write(&p, s.tracker.doc()).unwrap();
        drop(s);
        // 글이 더 바뀐 뒤에도 묻지 않는다
        let mut s = open(&p);
        type_at_end(&mut s, 50, " 더 씀.");
        s.leave(60).unwrap();
        drop(s);
        assert!(open(&p).lost_view().unwrap().is_none());
        end(&p);
    }

    /// 밖에서 고친 글 위에 쓰다 꺼졌고, 파일이 또 밖에서 바뀌었다. 저장한 글이 아니라 열었던 글에 이어 붙인다
    #[test]
    fn edits_go_on_top_of_the_text_that_was_open() {
        let p = doc("outside", "가.");
        let mut s = open(&p);
        type_at_end(&mut s, 10, " 나.");
        s.leave(20).unwrap();
        drop(s);
        std::fs::write(&p, "밖에서 바꾼 긴 글이다.").unwrap();
        let mut s = open(&p);
        type_at_end(&mut s, 30, " 잃음.");
        drop(s);
        std::fs::write(&p, "또 바꿈.").unwrap();
        let mut s = open(&p);
        s.restore_lost(40).unwrap();
        assert_eq!(read(&p), "밖에서 바꾼 긴 글이다. 잃음.");
        assert!(versions(&p).contains(&"또 바꿈.".to_string()));
        end(&p);
    }

    /// 화면과 어긋나 다시 맞춘 글은 편집만으로 만들 수 없다. 맞춘 글을 기준으로 삼는다
    #[test]
    fn a_resynced_copy_is_a_new_base() {
        let p = doc("resync", "가.");
        let mut s = open(&p);
        type_at_end(&mut s, 10, " 한 번");
        s.record(&[edit(11, 99, "없는 글", "", Via::Delete)], None)
            .unwrap();
        s.resync("가. 한 번 맞춘 글");
        drop(s); // 맞춘 뒤 편집이 없어도 저장하지 못한 글이다
        let mut s = open(&p);
        assert_eq!(s.lost_view().unwrap().unwrap().lost, " 한 번 맞춘 글");
        type_at_end(&mut s, 20, "!");
        s.resync("가. 다른 글");
        type_at_end(&mut s, 30, " 더");
        drop(s);
        assert_eq!(open(&p).lost_view().unwrap().unwrap().lost, " 다른 글 더");
        end(&p);
    }

    /// 되살린 AI 글이 사람 글이 되지 않는다
    #[test]
    fn restored_text_keeps_who_wrote_it() {
        let p = doc("origin", "가.\n\n");
        let mut s = open(&p);
        let made = json!({ "make": 7, "text": "AI가 쓴 문장." }).to_string();
        s.store.append_event(5, kind::MADE, &made).unwrap();
        let mut ai = edit(10, 4, "", "AI가 쓴 문장.", Via::AiWrite);
        ai.make = Some(7);
        s.record(&[ai], None).unwrap();
        type_at_end(&mut s, 11, "\n\n내 문장.");
        let before = s.prov.spans();
        drop(s);
        let mut s = open(&p);
        s.restore_lost(20).unwrap();
        assert_eq!(s.prov.spans(), before);
        drop(s);
        let s = open(&p);
        assert_eq!(s.prov.spans(), before);
        assert!(!s.human_doc().contains("AI가 쓴"));
        end(&p);
    }

    #[test]
    fn nothing_changes_when_the_current_text_cannot_be_kept() {
        let p = doc("keep-fails", "지금 글.");
        let mut s = open(&p);
        type_at_end(&mut s, 10, " 잃은 글.");
        drop(s);
        std::fs::write(p.with_file_name(".yeobaek").join("판"), "폴더가 아니다").unwrap();
        let mut s = open(&p);
        assert_eq!(s.lost_view().unwrap().unwrap().file, None);
        assert!(
            s.restore_lost(20)
                .unwrap_err()
                .contains("되살리지 않았습니다")
        );
        assert_eq!(read(&p), "지금 글.");
        assert!(s.lost_view().unwrap().is_some(), "다시 해 볼 수 있다");
        end(&p);
    }

    #[test]
    fn differing_finds_the_middle() {
        assert_eq!(differing("가나다라", "가라"), ("나다", ""));
        assert_eq!(differing("가가", "가가가"), ("", "가"));
        assert_eq!(differing("a😀b", "a😁b"), ("😀", "😁"));
        assert_eq!(differing("", "가"), ("", "가"));
    }
}
