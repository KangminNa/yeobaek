//! 아티팩트 블록: 도표, 표, 인용.
//!
//! 본문에는 블록 자리 줄 하나(`[[블록 3]]`)만 있다. 데이터와 그리기 명세는 글 폴더 `블록/3/v1/`(`block.json`, `data.csv`)에
//! 버전마다 남고, 편집기가 그 줄을 블록으로 그린다. 글 파일을 다른 앱에서 열어도 자리 줄과 데이터 폴더가 남는다.
//!
//! 흐름: 써줘 칸에 `/도표 …`, `/표 …`, `/인용 …` → [`Session::new_block`](번호) → 화면이 그 자리에 자리 줄을 넣는다
//! (`Via::Block`, 작성 출처는 사람 아님) → [`Session::begin_block`](잠금 안: 맥락과 근거) → 두뇌(잠금 밖, 쓰는 동안)
//! → [`Session::finish_block`](근거 확인을 지난 버전만 파일과 표에). 블록을 누르면 패널에서 말로 고치고(새 버전),
//! 이전 버전으로 돌아가고, 캡션을 쓴다(캡션은 사용자가 쓴다).
//!
//! 근거(`evidence`)는 칸 아래 보인 맥락 항목에서만 만든다: 모은 자료(확인을 지난 인용 구절), 서재 조각, 쓰는 곳 문단.
//! 칩에서 빼면 근거에서도 빠진다(보이는 것이 맥락이다).

use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::json;
use yeobaek_brain::block::{BlockData, BlockKind, BlockRequest, Checked, Evidence};
use yeobaek_brain::proxy::Routed;
use yeobaek_brain::{BrainError, ContextPart};
use yeobaek_core::card::CardStatus;
use yeobaek_store::{BlockRow, BlockVersionRow, UsageRow, kind};

use crate::session::{Clock, Session};

/// 본문의 블록 자리 줄
pub fn marker(id: i64) -> String {
    format!("[[블록 {id}]]")
}

/// 자리 줄이면 블록 번호
/// 화면(`block-mark.ts`의 `MARKER`)과 같은 규칙: 줄 전체가 정확히 `[[블록 N]]`(N은 0으로 시작하지 않는 숫자).
/// 앞뒤 공백, `+3`, `03`은 자리 줄이 아니다(화면이 글로 보이는 줄을 앱이 블록으로 세지 않게)
pub fn marker_id(line: &str) -> Option<i64> {
    let n = line.strip_prefix("[[블록 ")?.strip_suffix("]]")?;
    if n.is_empty() || n.starts_with('0') || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    n.parse().ok()
}

/// 자리 줄을 뺀 본문(글자 수 등)
pub fn without_markers(doc: &str) -> String {
    if !doc.contains("[[블록 ") {
        return doc.to_string();
    }
    doc.split('\n')
        .filter(|l| marker_id(l).is_none())
        .collect::<Vec<_>>()
        .join("\n")
}

/// 화면에 보일 블록
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BlockView {
    pub id: i64,
    pub kind: BlockKind,
    pub caption: String,
    /// 지금 버전(0이면 아직 없음)
    pub version: i64,
    /// 지금 버전의 데이터. 파일이 없어졌으면 없다
    pub data: Option<BlockData>,
    pub versions: Vec<VersionView>,
    /// 방금 요청을 만들지 않았거나 실패한 까닭(그 요청의 답에만)
    pub declined: Option<String>,
    /// 방금 요청에서 근거와 맞지 않아 버린 행 수
    pub dropped: usize,
    /// 사진: 지금 버전의 그림(`data:` 주소). 화면에 파일 권한을 주지 않으므로 바이트를 실어 보낸다
    pub image: Option<String>,
    /// 다른 모델로 비교한 버전(비교 요청의 답에만). 지금 버전은 그대로다
    pub candidate: Option<Candidate>,
}

/// 비교로 만든 버전. "이것으로"를 누르면 지금 버전이 된다
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Candidate {
    pub version: i64,
    pub model: String,
    pub data: Option<BlockData>,
    pub image: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct VersionView {
    pub version: i64,
    pub at: u64,
    pub model: String,
    pub request: String,
}

/// 버전 폴더의 그림을 `data:` 주소로. 그림 꼴이 아니면(바뀐 파일) 보이지 않는다
fn picture_url(dir: &Path, file: &str) -> Option<String> {
    use base64::Engine as _;
    // 파일 이름은 우리가 쓴 것이지만, 바뀐 block.json이 폴더 밖을 가리키지 못하게 한다
    if file.contains(['/', '\\', ':']) || file.starts_with('.') {
        return None;
    }
    let bytes = std::fs::read(dir.join(file)).ok()?;
    let mime = yeobaek_brain::block::picture_mime(&bytes)?;
    Some(format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
}

/// 두뇌로 보낼 블록 요청
#[derive(Debug, Clone)]
pub struct Blocking {
    pub id: i64,
    pub at: u64,
    pub req: BlockRequest,
}

fn err(e: yeobaek_store::Error) -> String {
    format!("기록하지 못했습니다: {e}")
}

fn kind_of(row: &BlockRow) -> BlockKind {
    BlockKind::parse(&row.kind).unwrap_or_default()
}

fn kind_name(k: BlockKind) -> &'static str {
    match k {
        BlockKind::Chart => "chart",
        BlockKind::Table => "table",
        BlockKind::Quote => "quote",
        BlockKind::Photo => "photo",
    }
}

impl Session {
    /// 블록 폴더. 글 폴더(`글/<제목>/본문.txt`)면 `글/<제목>/블록`, 다른 이름의 글이면 `블록/<파일 이름>`
    /// (한 폴더의 여러 글이 번호를 나눠 쓰지 않게)
    pub(crate) fn blocks_dir(&self) -> PathBuf {
        let path = self.path();
        let parent = path.parent().unwrap_or(Path::new("."));
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        if stem == "본문" || stem.is_empty() {
            parent.join("블록")
        } else {
            parent.join("블록").join(stem)
        }
    }

    /// 빈 블록을 만든다. 화면은 받은 번호로 자리 줄을 넣는다
    /// 번호는 글 폴더 `블록/`에 이미 있는 폴더보다 크게 잡는다(이 글의 기록 `.yeobaek`이 없어졌거나
    /// 같은 폴더의 다른 글이 쓴 블록 파일을 덮어쓰지 않게)
    pub fn new_block(&mut self, kind: BlockKind, at_ms: u64) -> Result<i64, String> {
        let on_disk = std::fs::read_dir(self.blocks_dir())
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.file_name().to_str()?.parse::<i64>().ok())
            .max()
            .unwrap_or(0);
        self.store
            .add_block_from(at_ms, kind_name(kind), on_disk + 1)
            .map_err(err)
    }

    fn block_row(&self, id: i64) -> Result<BlockRow, String> {
        self.store
            .block(id)
            .map_err(err)?
            .ok_or_else(|| format!("블록 {id}을(를) 찾지 못했습니다"))
    }

    fn version_data(&self, row: &BlockRow) -> Result<Option<BlockData>, String> {
        Ok(self.version_files(row.id, row.current_version)?.0)
    }

    /// 버전 하나의 데이터와 그림(`data:` 주소). 파일이 없어졌으면 없다
    fn version_files(
        &self,
        id: i64,
        version: i64,
    ) -> Result<(Option<BlockData>, Option<String>), String> {
        if version == 0 {
            return Ok((None, None));
        }
        let versions = self.store.block_versions(id).map_err(err)?;
        let Some(v) = versions.iter().find(|v| v.version == version) else {
            return Ok((None, None));
        };
        let base = self.path().parent().unwrap_or(Path::new("."));
        let dir = base.join(&v.path);
        let data: Option<BlockData> = std::fs::read_to_string(dir.join("block.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok());
        let image = data
            .as_ref()
            .and_then(|d| d.image.as_ref())
            .and_then(|img| picture_url(&dir, &img.file));
        Ok((data, image))
    }

    pub fn block_view(&self, id: i64) -> Result<BlockView, String> {
        let row = self.block_row(id)?;
        let (data, image) = self.version_files(id, row.current_version)?;
        let mut view = self.block_view_of(&row)?;
        view.data = data;
        view.image = image;
        Ok(view)
    }

    fn block_view_of(&self, row: &BlockRow) -> Result<BlockView, String> {
        let id = row.id;
        let versions = self
            .store
            .block_versions(id)
            .map_err(err)?
            .into_iter()
            .map(|v| VersionView {
                version: v.version,
                at: v.at,
                model: v.model,
                request: v.request,
            })
            .collect();
        Ok(BlockView {
            id,
            kind: kind_of(row),
            caption: row.caption.clone(),
            version: row.current_version,
            data: None,
            versions,
            declined: None,
            dropped: 0,
            image: None,
            candidate: None,
        })
    }

    /// 이 글의 블록 모두(본문에 자리 줄이 없는 것도. 되돌리기로 돌아올 수 있다)
    pub fn blocks_view(&self) -> Result<Vec<BlockView>, String> {
        self.store
            .blocks()
            .map_err(err)?
            .iter()
            .map(|b| self.block_view(b.id))
            .collect()
    }

    /// 근거: 칸 아래 보인 항목(빼지 않은 것) 가운데 모은 자료, 서재 조각, 쓰는 곳 문단
    fn evidence(&self, cursor: Option<usize>, used: &[&str]) -> Result<Vec<Evidence>, String> {
        let mut out = Vec::new();
        if used.contains(&"cards") {
            for c in self
                .cards()?
                .into_iter()
                .filter(|c| !matches!(c.status, CardStatus::Bad | CardStatus::Faded))
                .take(crate::talk::CONTEXT_CARDS)
            {
                for s in &c.sources {
                    if let Some(q) = s.quote.as_deref().filter(|q| !q.trim().is_empty()) {
                        out.push(Evidence {
                            title: s.title.clone(),
                            locator: s.locator.clone(),
                            text: q.to_string(),
                        });
                    }
                }
            }
        }
        if used.contains(&"library") {
            let carded = self.store.card_locators().map_err(err)?;
            for h in self
                .library
                .iter()
                .filter(|h| !carded.contains(&h.key()))
                .take(crate::library::CONTEXT_HITS)
            {
                out.push(Evidence {
                    title: h.title.clone(),
                    locator: h.key(),
                    text: h.text.clone(),
                });
            }
        }
        if used.contains(&"near") {
            let (near, _) = crate::talk::near_cursor(self.tracker.doc(), cursor);
            // 블록 자리 줄은 글이 아니다
            let text: Vec<String> = near
                .iter()
                .map(|p| {
                    p.lines()
                        .filter(|l| marker_id(l).is_none())
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .filter(|p| !p.trim().is_empty())
                .collect();
            if !text.is_empty() {
                out.push(Evidence {
                    title: "본문".into(),
                    locator: "본문".into(),
                    text: text.join("\n\n"),
                });
            }
        }
        Ok(out)
    }

    /// 앞선 요청들: 지금 버전까지(되돌려 버린 뒤 버전은 빼고), 이어진 같은 요청은 하나로.
    /// 비교면 지금 버전의 요청은 뺀다(그것이 이번 요청이다)
    fn history(&self, row: &BlockRow, compare: bool) -> Result<Vec<String>, String> {
        let upto = if compare {
            row.current_version - 1
        } else {
            row.current_version
        };
        let mut out: Vec<String> = Vec::new();
        for v in self.store.block_versions(row.id).map_err(err)? {
            if v.version <= upto && out.last() != Some(&v.request) {
                out.push(v.request);
            }
        }
        Ok(out)
    }

    /// 요청을 만들고 block 이벤트를 남긴다. 버전이 있으면 그 버전을 고친다
    pub fn begin_block(
        &mut self,
        id: i64,
        instruction: &str,
        cursor: Option<usize>,
        exclude: &[String],
        compare: bool,
        clock: Clock,
    ) -> Result<Blocking, String> {
        let instruction = instruction.trim();
        if instruction.is_empty() {
            return Err("무엇을 만들지 적어 주세요".into());
        }
        let row = self.block_row(id)?;
        let mut used = Vec::new();
        let mut context = Vec::new();
        for (item, part) in self.context(cursor, clock)? {
            if item.fixed || !exclude.iter().any(|e| e == item.key) {
                used.push(item.key);
                // 자료·서재·문단은 번호 단 근거로 따로 간다
                if !matches!(item.key, "cards" | "library" | "near") {
                    context.extend(part);
                }
            }
        }
        let evidence = self.evidence(cursor, &used)?;
        let req = BlockRequest {
            kind: kind_of(&row),
            instruction: instruction.to_string(),
            purpose: self.purpose.raw.clone(),
            pins: self.store.pins().map_err(err)?,
            context: context.into_iter().collect::<Vec<ContextPart>>(),
            evidence,
            // 비교는 지금 버전을 고치지 않고, 지금 버전이 받은 요청을 처음부터 다시 만든다
            current: if compare {
                None
            } else {
                self.version_data(&row)?
            },
            history: self.history(&row, compare)?,
        };
        let data = json!({
            "block": id, "instruction": instruction, "context": used,
            "evidence": req.evidence.len(), "version": row.current_version, "compare": compare,
        });
        self.store
            .append_event(clock.now_ms, kind::BLOCK, &data.to_string())
            .map_err(err)?;
        Ok(Blocking {
            id,
            at: clock.now_ms,
            req,
        })
    }

    /// 답을 기록한다. 근거 확인을 지난 것만 새 버전(파일과 표)이 된다.
    /// `compare`면 새 버전을 지금 버전으로 바꾸지 않고 비교 후보로 돌려준다
    pub fn finish_block(
        &mut self,
        b: &Blocking,
        result: &Result<Routed<Checked>, BrainError>,
        day: &str,
        at_ms: u64,
        compare: bool,
    ) -> Result<BlockView, String> {
        let (why, dropped) = match result {
            Err(e) => (e.to_string(), vec![]),
            Ok(r) => {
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
                match &r.answer.data {
                    Some(data) => return self.add_version(b, r, data, at_ms, compare),
                    None => (
                        r.answer.declined.clone().unwrap_or_default(),
                        r.answer.dropped.clone(),
                    ),
                }
            }
        };
        let data = json!({ "block": b.id, "why": why, "dropped": dropped, "compare": compare });
        self.store
            .append_event(at_ms, kind::BLOCK_DECLINED, &data.to_string())
            .map_err(err)?;
        let mut view = self.block_view(b.id)?;
        view.declined = Some(why);
        view.dropped = dropped.len();
        Ok(view)
    }

    fn add_version(
        &mut self,
        b: &Blocking,
        r: &Routed<Checked>,
        data: &BlockData,
        at_ms: u64,
        compare: bool,
    ) -> Result<BlockView, String> {
        let next = self.store.block_versions(b.id).map_err(err)?.len() as i64 + 1;
        let dir = self
            .blocks_dir()
            .join(b.id.to_string())
            .join(format!("v{next}"));
        if let Some(parent) = dir.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        // 있는 버전 폴더는 덮어쓰지 않는다(버전은 지우지 않는다)
        std::fs::create_dir(&dir).map_err(|e| match e.kind() {
            std::io::ErrorKind::AlreadyExists => format!(
                "{}이(가) 이미 있어 덮어쓰지 않았습니다. 이 글의 기록(.yeobaek)이 바뀌었을 수 있습니다",
                dir.display()
            ),
            _ => format!("{}: {e}", dir.display()),
        })?;
        let json = serde_json::to_string_pretty(data).map_err(|e| e.to_string())?;
        std::fs::write(dir.join("block.json"), json)
            .map_err(|e| format!("블록을 쓰지 못했습니다: {e}"))?;
        match (&data.image, &r.answer.picture) {
            (Some(img), Some(pic)) => std::fs::write(dir.join(&img.file), &pic.bytes)
                .map_err(|e| format!("그림을 쓰지 못했습니다: {e}"))?,
            (Some(_), None) => return Err("그림 바이트가 없습니다".into()),
            _ if matches!(data.kind, BlockKind::Chart | BlockKind::Table) => {
                std::fs::write(dir.join("data.csv"), data.csv())
                    .map_err(|e| format!("블록을 쓰지 못했습니다: {e}"))?
            }
            _ => {}
        }
        let base = self.path().parent().unwrap_or(Path::new("."));
        let rel = dir
            .strip_prefix(base)
            .unwrap_or(&dir)
            .to_string_lossy()
            .to_string();
        let who = format!("{}/{}", r.brain, r.model);
        let version = self
            .store
            .add_block_version_as(
                &BlockVersionRow {
                    block_id: b.id,
                    at: at_ms,
                    model: who.clone(),
                    request: b.req.instruction.clone(),
                    path: rel,
                    ..Default::default()
                },
                !compare,
            )
            .map_err(err)?;
        let ev = json!({
            "block": b.id, "version": version, "model": who, "dropped": r.answer.dropped,
            "compare": compare,
        });
        self.store
            .append_event(at_ms, kind::BLOCK_MADE, &ev.to_string())
            .map_err(err)?;
        let mut view = self.block_view(b.id)?;
        view.dropped = r.answer.dropped.len();
        if compare {
            let (data, image) = self.version_files(b.id, version)?;
            view.candidate = Some(Candidate {
                version,
                model: who,
                data,
                image,
            });
        }
        Ok(view)
    }

    /// 지금 버전을 바꾼다(이전 버전으로 돌아가기)
    pub fn set_block_version(
        &mut self,
        id: i64,
        version: i64,
        at_ms: u64,
    ) -> Result<BlockView, String> {
        if !self.store.set_block_version(id, version).map_err(err)? {
            return Err(format!("블록 {id}에 버전 {version}이(가) 없습니다"));
        }
        let data = json!({ "block": id, "version": version });
        self.store
            .append_event(at_ms, kind::BLOCK_VERSION, &data.to_string())
            .map_err(err)?;
        self.block_view(id)
    }

    /// 캡션은 사용자가 쓴다
    pub fn set_block_caption(&mut self, id: i64, caption: &str) -> Result<BlockView, String> {
        if !self
            .store
            .set_block_caption(id, caption.trim())
            .map_err(err)?
        {
            return Err(format!("블록 {id}을(를) 찾지 못했습니다"));
        }
        self.block_view(id)
    }

    /// 자리 줄 넣기가 맞는가: 빈 곳에, 있는 블록의 자리 줄 그대로
    pub(crate) fn is_block_insert(&self, deleted: &str, inserted: &str) -> bool {
        deleted.is_empty()
            && marker_id(inserted).is_some_and(|id| self.store.block(id).ok().flatten().is_some())
    }
}

#[cfg(test)]
mod tests {
    use yeobaek_brain::block::{BlockDraft, ChartSpec, ChartType, check};
    use yeobaek_brain::mock::MockBrain;
    use yeobaek_core::edit::{Edit, Via};
    use yeobaek_core::provenance::Origin;

    use super::*;
    use crate::session::tests::{clock, temp_dir};

    fn open(dir: &Path, text: &str) -> Session {
        let path = dir.join("본문.txt");
        std::fs::write(&path, text).unwrap();
        Session::open(&path).unwrap().0
    }

    fn open_again(dir: &Path) -> Session {
        Session::open(&dir.join("본문.txt")).unwrap().0
    }

    fn insert(s: &mut Session, at: usize, text: &str, via: Via) {
        s.record(
            &[Edit {
                at_ms: 1,
                pos: at,
                deleted: String::new(),
                inserted: text.into(),
                via,
                make: None,
            }],
            None,
        )
        .unwrap();
    }

    fn run(s: &mut Session, b: &Blocking) -> BlockView {
        let mut brain = MockBrain::from_model("m");
        let result = yeobaek_brain::make_block(&mut brain, &b.req).map(|answer| Routed {
            answer,
            brain: "mock".into(),
            model: "m".into(),
        });
        s.finish_block(b, &result, "2026-12-20", 5_000, false)
            .unwrap()
    }

    fn run_as(s: &mut Session, b: &Blocking, model: &str, compare: bool) -> BlockView {
        let mut brain = MockBrain::from_model(model);
        let result = yeobaek_brain::make_block(&mut brain, &b.req).map(|answer| Routed {
            answer,
            brain: "mock".into(),
            model: model.into(),
        });
        s.finish_block(b, &result, "2026-12-20", 5_000, compare)
            .unwrap()
    }

    /// 10-6: 사진은 그림 파일로 남고, 화면에는 data 주소로 간다. 본문·목적은 이미지 모델로 가지 않는다
    #[test]
    fn photo_versions_keep_the_picture_file() {
        let dir = temp_dir("block-photo");
        let mut s = open(&dir, "비밀 문단 숫자 42.\n\n");
        let id = s.new_block(BlockKind::Photo, 1).unwrap();
        let b = s
            .begin_block(id, "안개 낀 숲길", None, &[], false, clock(2))
            .unwrap();
        let v = run(&mut s, &b);
        assert_eq!((v.kind, v.version), (BlockKind::Photo, 1));
        let img = v.data.as_ref().unwrap().image.clone().unwrap();
        assert_eq!(img.prompt, "안개 낀 숲길");
        assert!(!img.prompt.contains("비밀"));
        let file = dir
            .join("블록")
            .join(id.to_string())
            .join("v1")
            .join(&img.file);
        assert!(std::fs::read(&file).unwrap().starts_with(b"\x89PNG"));
        assert!(
            !dir.join("블록")
                .join(id.to_string())
                .join("v1/data.csv")
                .exists()
        );
        assert!(
            v.image
                .as_deref()
                .unwrap()
                .starts_with("data:image/png;base64,")
        );

        // 그림 꼴이 아니면 버전이 생기지 않는다
        let b = s
            .begin_block(id, "깨진 그림", None, &[], false, clock(3))
            .unwrap();
        let v = run(&mut s, &b);
        assert_eq!(v.version, 1);
        assert!(v.declined.unwrap().contains("그림 파일이 아니"));

        // 파일을 그림 아닌 것으로 바꾸거나 block.json이 폴더 밖을 가리키면 보이지 않는다
        std::fs::write(&file, "<svg onload=x>").unwrap();
        assert_eq!(s.block_view(id).unwrap().image, None);
        assert_eq!(picture_url(&dir, "../본문.txt"), None);
    }

    /// 기록(.yeobaek)을 잃어도 있는 블록 파일을 덮어쓰지 않는다
    #[test]
    fn lost_records_never_overwrite_block_files() {
        let dir = temp_dir("block-lost");
        let mut s = open(&dir, "처음 75.8%, 가운데 53.8%, 끝 70.1%.\n\n");
        let id = s.new_block(BlockKind::Table, 1).unwrap();
        let b = s.begin_block(id, "표", None, &[], false, clock(2)).unwrap();
        run_as(&mut s, &b, "a", false);
        let first = std::fs::read_to_string(dir.join("블록/1/v1/block.json")).unwrap();
        drop(s);
        std::fs::remove_dir_all(dir.join(".yeobaek")).unwrap();
        let mut s = open_again(&dir);
        let id = s.new_block(BlockKind::Table, 3).unwrap();
        assert_eq!(id, 2, "디스크에 있는 번호 다음");
        let b = s.begin_block(id, "표", None, &[], false, clock(4)).unwrap();
        run_as(&mut s, &b, "a", false);
        assert_eq!(
            std::fs::read_to_string(dir.join("블록/1/v1/block.json")).unwrap(),
            first
        );
        assert!(dir.join("블록/2/v1/block.json").exists());
        assert_eq!(picture_url(&dir, "C:x.png"), None);
    }

    /// 10-6: 다른 모델로 비교하면 버전은 남지만 지금 버전은 그대로고, 고르면 바뀐다
    #[test]
    fn compare_keeps_the_current_version() {
        let dir = temp_dir("block-compare");
        let mut s = open(&dir, "처음 75.8%, 가운데 53.8%, 끝 70.1%.\n\n");
        let id = s.new_block(BlockKind::Table, 1).unwrap();
        let b = s
            .begin_block(id, "자리별 정확도 표", None, &[], false, clock(2))
            .unwrap();
        assert_eq!(run_as(&mut s, &b, "a", false).version, 1);
        let b = s
            .begin_block(id, "자리별 정확도 표", None, &[], true, clock(3))
            .unwrap();
        // 비교는 지금 버전을 고치지 않고 같은 요청을 처음부터: 지금 버전도, 그 요청도 기록에 없다
        assert!(b.req.current.is_none());
        assert!(b.req.history.is_empty());
        let v = run_as(&mut s, &b, "b", true);
        assert_eq!(v.version, 1, "지금 버전은 그대로");
        let c = v.candidate.unwrap();
        assert_eq!((c.version, c.model.as_str()), (2, "mock/b"));
        assert!(c.data.is_some());
        assert_eq!(v.versions.len(), 2);
        // 고르지 않은 후보(v2)는 고칠 때의 기록에 들어가지 않는다(같은 요청은 하나로)
        let b = s
            .begin_block(id, "끝 행 빼기", None, &[], false, clock(4))
            .unwrap();
        assert_eq!(b.req.history, ["자리별 정확도 표"]);
        assert!(b.req.current.is_some());
        assert_eq!(s.set_block_version(id, 2, 4).unwrap().version, 2);
        assert_eq!(s.store().event_count(kind::BLOCK_MADE).unwrap(), 2);
    }

    /// 되돌려 버린 버전의 요청은 다음 고치기의 기록에 들어가지 않는다
    #[test]
    fn history_stops_at_the_current_version() {
        let dir = temp_dir("block-history");
        let mut s = open(&dir, "처음 75.8%, 가운데 53.8%, 끝 70.1%.\n\n");
        let id = s.new_block(BlockKind::Table, 1).unwrap();
        for (i, req) in ["표", "끝 행 빼기", "가운데 행 빼기"].iter().enumerate() {
            let b = s
                .begin_block(id, req, None, &[], false, clock(10 + i as u64))
                .unwrap();
            run_as(&mut s, &b, "a", false);
        }
        s.set_block_version(id, 1, 20).unwrap();
        let b = s
            .begin_block(id, "제목 바꾸기", None, &[], false, clock(21))
            .unwrap();
        assert_eq!(b.req.history, ["표"]);
        // 지금 버전(v1)을 다른 모델로 비교하면 v1이 받은 그대로: 기록 없이 "표"
        let b = s.begin_block(id, "표", None, &[], true, clock(22)).unwrap();
        assert!(b.req.history.is_empty());
    }

    #[test]
    fn markers_are_read_only_when_exact() {
        assert_eq!(marker(3), "[[블록 3]]");
        assert_eq!(marker_id("[[블록 3]]"), Some(3));
        assert_eq!(without_markers("가\n[[블록 3]]\n나"), "가\n나");
        for bad in [
            "[[블록 0]]",
            "[[블록 x]]",
            "[[블록 3]] 뒤",
            "[블록 3]",
            " [[블록 3]] ",
            "[[블록 +3]]",
            "[[블록 03]]",
        ] {
            assert_eq!(marker_id(bad), None, "{bad}");
        }
    }

    #[test]
    fn chart_is_made_from_the_paragraph_numbers_and_versions_are_kept() {
        let dir = temp_dir("block");
        let text = "처음에 두면 정확도가 75.8%, 가운데 두면 53.8%였다.\n\n";
        let mut s = open(&dir, text);
        let id = s.new_block(BlockKind::Chart, 1).unwrap();

        // 자리 줄은 있는 블록 번호일 때만 블록 넣기로 친다. 사람 글이 아니다
        let end = text.encode_utf16().count();
        insert(&mut s, end, &marker(id), Via::Block);
        assert_eq!(s.store().event_count(kind::BLOCK_INSERT).unwrap(), 1);
        assert!(!s.human_doc().contains("블록"));
        let end = s.tracker.doc().encode_utf16().count();
        insert(&mut s, end, &format!("\n\n{}", marker(99)), Via::Block);
        assert_eq!(s.store().event_count(kind::BLOCK_INSERT).unwrap(), 1);
        assert!(s.prov.spans().iter().any(|g| g.origin == Origin::Unknown));

        let b = s
            .begin_block(
                id,
                "위치별 정확도를 막대로",
                Some(0),
                &[],
                false,
                clock(2_000),
            )
            .unwrap();
        assert_eq!(b.req.evidence.len(), 1, "쓰는 곳 문단이 근거");
        assert!(!b.req.evidence[0].text.contains("[[블록"));
        let v = run(&mut s, &b);
        assert_eq!(v.version, 1);
        let data = v.data.clone().unwrap();
        assert_eq!(data.rows.len(), 2, "지어낸 행은 버린다");
        assert_eq!(v.dropped, 1);
        assert_eq!(data.sources[0].title, "본문");
        let folder = dir.join("블록").join(id.to_string()).join("v1");
        assert!(folder.join("block.json").exists());
        assert!(
            std::fs::read_to_string(folder.join("data.csv"))
                .unwrap()
                .contains("75.8")
        );

        // 말로 고치면 새 버전. 요청에는 지금 버전과 앞 요청이 간다
        let b2 = s
            .begin_block(id, "선으로", Some(0), &[], false, clock(6_000))
            .unwrap();
        assert_eq!(b2.req.history, ["위치별 정확도를 막대로"]);
        assert!(b2.req.current.is_some());
        let v2 = run(&mut s, &b2);
        assert_eq!(v2.version, 2);
        assert_eq!(v2.data.unwrap().chart.unwrap().kind, ChartType::Line);
        assert_eq!(v2.versions.len(), 2);

        // 이전 버전으로 돌아간다. 버전은 남는다
        let back = s.set_block_version(id, 1, 7_000).unwrap();
        assert_eq!(back.data.unwrap().chart.unwrap().kind, ChartType::Bar);
        assert_eq!(back.versions.len(), 2);
        assert!(s.set_block_version(id, 5, 7_000).is_err());
        assert_eq!(
            s.set_block_caption(id, " 그림 1. 위치별 정확도 ")
                .unwrap()
                .caption,
            "그림 1. 위치별 정확도"
        );
        assert_eq!(s.blocks_view().unwrap().len(), 1);
    }

    #[test]
    fn excluded_context_is_not_evidence_and_nothing_is_made_without_it() {
        let dir = temp_dir("block-none");
        let mut s = open(&dir, "처음 75.8%, 가운데 53.8%.");
        let id = s.new_block(BlockKind::Table, 1).unwrap();
        let b = s
            .begin_block(
                id,
                "표로",
                Some(0),
                &["near".to_string()],
                false,
                clock(2_000),
            )
            .unwrap();
        assert!(b.req.evidence.is_empty());
        let v = run(&mut s, &b);
        assert_eq!(v.version, 0);
        assert!(v.declined.unwrap().contains("숫자가 있는 근거가 없습니다"));
        assert_eq!(s.store().event_count(kind::BLOCK_DECLINED).unwrap(), 1);
        assert!(
            s.begin_block(id, "  ", None, &[], false, clock(3_000))
                .is_err()
        );
    }

    #[test]
    fn a_failed_check_never_becomes_a_version() {
        let dir = temp_dir("block-check");
        let mut s = open(&dir, "숫자 없음");
        let id = s.new_block(BlockKind::Chart, 1).unwrap();
        let b = s
            .begin_block(id, "도표", None, &[], false, clock(2_000))
            .unwrap();
        let draft = BlockDraft {
            ok: true,
            columns: vec!["a".into(), "b".into()],
            rows: vec![vec!["x".into(), "42".into()]],
            row_sources: vec![1],
            chart: Some(ChartSpec::default()),
            ..Default::default()
        };
        let answer = check(BlockKind::Chart, &draft, &b.req.evidence);
        let v = s
            .finish_block(
                &b,
                &Ok(Routed {
                    answer,
                    brain: "mock".into(),
                    model: "m".into(),
                }),
                "2026-12-20",
                3_000,
                false,
            )
            .unwrap();
        assert_eq!(v.version, 0);
        assert!(v.declined.is_some());
        assert!(!dir.join("블록").exists());
    }
}
