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
use yeobaek_store::{BlockRow, BlockVersionRow, kind};

use crate::session::{Clock, Session, err};

/// 카드 인용 블록 버전의 "모델" 칸(모델을 부르지 않았다)
pub const CARD_MODEL: &str = "카드 그대로";

/// 카드로 만든 표·도표는 제목을 비운다: 해석은 담지 않고 캡션은 사용자가 쓴다
pub fn without_title(result: &mut Result<Routed<Checked>, BrainError>) {
    if let Ok(r) = result
        && let Some(d) = r.answer.data.as_mut()
    {
        d.title.clear();
    }
}

/// 본문의 블록 자리 줄
pub fn marker(id: i64) -> String {
    format!("[[블록 {id}]]")
}

/// 자리 줄이면 블록 번호
pub use yeobaek_core::doc::marker_id;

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

    /// 카드를 끌어다 놓은 블록(11-3). 근거는 그 카드의 원문 구절뿐이고, 목적·대화·본문은 보내지 않는다.
    /// 이미 버전이 있는 블록에는 하지 않는다(고치기는 블록 대화로)
    pub fn begin_card_block(
        &mut self,
        id: i64,
        card: &str,
        clock: Clock,
    ) -> Result<Blocking, String> {
        let row = self.block_row(id)?;
        let kind = kind_of(&row);
        let instruction = match kind {
            BlockKind::Table => yeobaek_brain::block::CARD_TABLE,
            BlockKind::Chart => yeobaek_brain::block::CARD_CHART,
            BlockKind::Quote => yeobaek_brain::block::CARD_QUOTE,
            BlockKind::Photo => return Err("카드로는 표, 도표, 인용만 만듭니다".into()),
        };
        if row.current_version > 0 {
            return Err("이미 내용이 있는 블록입니다. 블록 대화로 고쳐 주세요".into());
        }
        let c = self
            .all_cards()?
            .into_iter()
            .find(|c| c.id == card && c.status != CardStatus::Bad)
            .ok_or("카드를 찾지 못했습니다")?;
        let evidence: Vec<Evidence> = c
            .sources
            .iter()
            .filter_map(|s| {
                let q = s.quote.as_deref()?.trim();
                (!q.is_empty()).then(|| Evidence {
                    title: s.title.clone(),
                    locator: s.locator.clone(),
                    text: q.to_string(),
                })
            })
            .collect();
        if evidence.is_empty() {
            return Err("이 카드에는 원문 구절이 없어 블록으로 만들 수 없습니다".into());
        }
        if kind != BlockKind::Quote
            && evidence
                .iter()
                .all(|e| yeobaek_brain::scholar::numbers(&e.text).is_empty())
        {
            return Err(
                "이 카드의 원문 구절에는 숫자가 없어 표나 도표로 만들 수 없습니다. 인용으로 놓아 주세요"
                    .into(),
            );
        }
        let req = BlockRequest {
            kind,
            instruction: instruction.to_string(),
            evidence,
            ..Default::default()
        };
        let data = json!({
            "block": id, "instruction": instruction, "card": c.id, "context": [],
            "evidence": req.evidence.len(), "version": row.current_version, "compare": false,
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

    /// 카드 인용 블록: 모델 없이 카드의 첫 원문 구절 그대로. 구절 확인(`check`)은 똑같이 지난다
    pub fn finish_card_quote(
        &mut self,
        b: &Blocking,
        day: &str,
        at_ms: u64,
    ) -> Result<BlockView, String> {
        let draft = yeobaek_brain::block::card_quote(&b.req.evidence);
        let checked = yeobaek_brain::block::check(BlockKind::Quote, &draft, &b.req.evidence);
        let routed = Routed {
            answer: checked,
            brain: "여백".into(),
            model: CARD_MODEL.into(),
        };
        self.finish_block(b, &Ok(routed), day, at_ms, false)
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
        self.in_place()?; // 둘 곳이 없으면 두뇌를 부르지 않는다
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
                // 모델을 부르지 않은 블록(카드 인용)은 사용량이 없다
                if r.answer.usage != Default::default() {
                    self.count_usage(day, r, &r.answer.usage);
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
        self.in_place()?; // 두뇌를 기다리는 사이에 폴더 이름을 바꿨을 수 있다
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
    /// 블록 자리 줄 넣기인가: 지우는 것 없이, 있는 블록의 자리 줄 한 줄과 그 앞뒤 줄바꿈만 넣는다.
    /// 화면은 줄을 나누려고 `"\n[[블록 3]]\n"`처럼 넣는다
    pub(crate) fn is_block_insert(&self, deleted: &str, inserted: &str) -> bool {
        let line = inserted.trim_matches('\n');
        deleted.is_empty()
            && !line.contains('\n')
            && marker_id(line).is_some_and(|id| self.store.block(id).ok().flatten().is_some())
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

    fn add_card(s: &Session, id: &str, status: &str, quote: Option<&str>) {
        let sources = json!([{ "title": "도시 기온 조사", "locator": "https://example.org/heat", "quote": quote }]);
        s.store
            .add_card(&yeobaek_store::CardRow {
                id: id.into(),
                kind: "evidence".into(),
                about: "도시 기온".into(),
                summary: "가 도시가 가장 많이 낮아졌다는 해석".into(),
                sources: sources.to_string(),
                keywords: "[]".into(),
                anchor_text: String::new(),
                status: status.into(),
                trigger_reason: "{}".into(),
                created_at: 1,
            })
            .unwrap();
    }

    const NUMBERS: &str = "가 도시는 2.1도, 나 도시는 1.4도, 다 도시는 0.8도 낮았다.";

    /// 11-3: 카드를 놓으면 그 카드의 원문 구절만 근거가 된다. 인용은 모델 없이 구절 그대로,
    /// 표는 숫자가 구절에 있는 행만, 제목은 비운다(해석 없음). 목적과 본문은 가지 않는다
    #[test]
    fn dropped_cards_become_blocks_without_interpretation() {
        let dir = temp_dir("block-card");
        let mut s = open(&dir, "비밀 문단 숫자 42.\n\n");
        s.purpose = yeobaek_core::purpose::Purpose::parse("## 한 문장으로\n비밀 목적\n");
        add_card(&s, "c1", "new", Some(NUMBERS));
        add_card(&s, "c2", "new", Some("나무 그늘은 걷는 사람을 쉬게 한다."));
        add_card(&s, "c3", "bad", Some(NUMBERS));
        add_card(&s, "c4", "new", None);

        // 인용: 모델 없음, 구절 그대로, 사용량 없음
        let id = s.new_block(BlockKind::Quote, 1).unwrap();
        let b = s.begin_card_block(id, "c1", clock(2)).unwrap();
        let v = s.finish_card_quote(&b, "2026-12-23", 3).unwrap();
        let d = v.data.as_ref().unwrap();
        assert_eq!(d.quote.as_ref().unwrap().text, NUMBERS);
        assert_eq!(d.title, "");
        assert_eq!(d.sources[0].locator, "https://example.org/heat");
        assert_eq!(v.versions[0].model, format!("여백/{CARD_MODEL}"));
        assert!(s.store.usage_on("2026-12-23").unwrap().is_empty());
        // 이미 버전이 있으면 다시 놓지 않는다
        assert!(
            s.begin_card_block(id, "c1", clock(4))
                .unwrap_err()
                .contains("이미 내용이")
        );

        // 표: 근거는 카드 구절 하나뿐, 목적·본문 없음
        let id = s.new_block(BlockKind::Table, 5).unwrap();
        let b = s.begin_card_block(id, "c1", clock(6)).unwrap();
        assert_eq!(b.req.evidence.len(), 1);
        assert_eq!(b.req.evidence[0].text, NUMBERS);
        assert!(b.req.purpose.is_empty() && b.req.context.is_empty() && b.req.pins.is_empty());
        assert_eq!(b.req.instruction, yeobaek_brain::block::CARD_TABLE);
        let mut brain = MockBrain::from_model("m");
        let mut result = yeobaek_brain::make_block(&mut brain, &b.req).map(|answer| Routed {
            answer,
            brain: "mock".into(),
            model: "m".into(),
        });
        assert!(
            !result
                .as_ref()
                .unwrap()
                .answer
                .data
                .as_ref()
                .unwrap()
                .title
                .is_empty(),
            "시험 두뇌는 제목을 단다"
        );
        without_title(&mut result);
        let v = s.finish_block(&b, &result, "2026-12-23", 7, false).unwrap();
        let d = v.data.as_ref().unwrap();
        assert_eq!(d.title, "");
        for row in &d.rows {
            for n in yeobaek_brain::scholar::numbers(&row.join(" ")) {
                assert!(NUMBERS.contains(&n), "{n}");
            }
        }
        assert!(!d.rows.is_empty());
        // 요청 기록에 카드가 남는다
        let ev = s.store.recent_events(&[kind::BLOCK], 1).unwrap();
        assert!(ev[0].data.contains("\"card\":\"c1\""), "{}", ev[0].data);

        // 놓을 수 없는 경우
        let t = s.new_block(BlockKind::Table, 8).unwrap();
        assert!(
            s.begin_card_block(t, "c2", clock(9))
                .unwrap_err()
                .contains("숫자가 없어")
        );
        assert!(
            s.begin_card_block(t, "c3", clock(9))
                .unwrap_err()
                .contains("찾지 못했")
        );
        assert!(
            s.begin_card_block(t, "c4", clock(9))
                .unwrap_err()
                .contains("원문 구절이 없어")
        );
        assert!(s.begin_card_block(t, "없음", clock(9)).is_err());
        let q = s.new_block(BlockKind::Quote, 10).unwrap();
        assert!(
            s.begin_card_block(q, "c2", clock(11)).is_ok(),
            "숫자 없는 구절도 인용은 된다"
        );
        let p = s.new_block(BlockKind::Photo, 12).unwrap();
        assert!(
            s.begin_card_block(p, "c1", clock(13))
                .unwrap_err()
                .contains("표, 도표, 인용만")
        );
    }

    /// 만드는 사이에 글 폴더 이름을 바꿨으면 옛 이름의 폴더를 새로 만들지 않는다(글이 두 폴더로 갈라진다)
    #[test]
    fn a_block_does_not_bring_back_a_renamed_folder() {
        let base = temp_dir("block-renamed");
        let (dir, new) = (base.join("첫 글"), base.join("새 이름"));
        std::fs::create_dir(&dir).unwrap();
        let mut s = open(&dir, "안개 낀 숲.\n\n");
        let id = s.new_block(BlockKind::Photo, 1).unwrap();
        let ask = |s: &mut Session| s.begin_block(id, "숲길", None, &[], false, clock(2));
        let b = ask(&mut s).unwrap();
        let mut brain = MockBrain::from_model("m");
        let made = yeobaek_brain::make_block(&mut brain, &b.req).map(|answer| Routed {
            answer,
            brain: "mock".into(),
            model: "m".into(),
        });
        std::fs::rename(&dir, &new).unwrap();
        let e = s
            .finish_block(&b, &made, "2026-12-20", 3, false)
            .unwrap_err();
        assert!(e.contains("첫 글"), "{e}");
        assert!(ask(&mut s).is_err(), "둘 곳이 없으면 두뇌를 부르지 않는다");
        assert!(!dir.exists());
        std::fs::remove_dir_all(&base).unwrap();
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

    /// 화면이 넣는 꼴(앞뒤 줄바꿈)도 자리 줄 넣기다. 자리 줄은 사람 글로 세지 않는다(초점 낱말, 신호)
    #[test]
    fn markers_with_line_breaks_are_block_inserts() {
        let dir = temp_dir("block-lines");
        let text = "Street trees cool the walkway.\n\nSo cities should plant trees first.";
        let mut s = open(&dir, text);
        let a = s.new_block(BlockKind::Quote, 1).unwrap();
        let b = s.new_block(BlockKind::Table, 1).unwrap();
        let end = text.encode_utf16().count();
        insert(&mut s, end, &format!("\n{}\n", marker(a)), Via::Block);
        insert(&mut s, 30, &format!("\n{}", marker(b)), Via::Block);
        assert_eq!(s.store().event_count(kind::BLOCK_INSERT).unwrap(), 2);
        assert_eq!(s.store().event_count(kind::AI_UNVERIFIED).unwrap(), 0);
        assert!(!s.human_doc().contains("블록"), "{:?}", s.human_doc());
        // 자리 줄 둘이나 다른 글이 섞이면 넣기가 아니다
        let end = s.tracker.doc().encode_utf16().count();
        insert(
            &mut s,
            end,
            &format!("{}\n{}", marker(a), marker(b)),
            Via::Block,
        );
        insert(&mut s, end, &format!("x\n{}", marker(a)), Via::Block);
        assert_eq!(s.store().event_count(kind::BLOCK_INSERT).unwrap(), 2);
    }

    /// 예전 기록: 자리 줄이 출처 "모름"(사람으로 셈)으로 남은 글을 다시 열어도 자리 줄은 사람 글이 아니다
    #[test]
    fn old_marker_lines_are_never_human_text() {
        let dir = temp_dir("block-old");
        let mut s = open(&dir, "앞 문단.\n[[블록 7]]\n\n뒤 문단.");
        let h = s.human_doc();
        assert!(!h.contains("블록"), "{h:?}");
        assert_eq!(
            h.chars().count(),
            s.tracker.doc().chars().count(),
            "자리는 그대로"
        );
        assert!(h.starts_with("앞 문단.\n") && h.ends_with("뒤 문단."));
        // 줄 전체가 자리 줄일 때만: 글 속의 같은 글자는 사람 글이다
        insert(&mut s, 0, "본문에 [[블록 7]]이라고 쓴다.\n", Via::Type);
        assert!(s.human_doc().contains("[[블록 7]]이라고"));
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
