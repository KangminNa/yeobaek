// 정보 칸 "목적": 보이기와 고치기. 양식에 적던 것은 저장을 누르지 않아도 글을 떠날 때(닫기, 다른 글 열기) 저장한다.
// 버리는 것은 "취소"를 누를 때뿐이다.

import * as backend from "./backend";
import { $ } from "./desk";
import { GENRE, purposeForm, renderPurpose, type PurposeForm, type PurposeValue } from "./panel";

export interface PurposeHandlers {
  /** 저장했다 */
  saved: (status: backend.Status) => void;
  failed: (why: string) => void;
  /** 양식을 닫았다 */
  closed: () => void;
}

/** 저장할 것이 달라졌는지 견줄 꼴. 빈칸과 앞뒤 공백은 파일에 쓰이지 않는다 */
const keyOf = (v: PurposeValue) =>
  JSON.stringify([v.kind, v.fields.map(([k, t]) => [k, t.trim()]).filter(([, t]) => t)]);

export function createPurpose(h: PurposeHandlers) {
  const box = $("purpose");
  let view: backend.PurposeView | null = null;
  /** 열린 양식과, 마지막으로 저장된 꼴 */
  let open: { form: PurposeForm; kept: string } | null = null;

  /** 파일에 있는 목적을 보인다. 양식은 닫는다 */
  function show(v: backend.PurposeView) {
    view = v;
    open = null;
    renderPurpose(box, v);
  }

  function close() {
    show(view!);
    h.closed();
  }

  const unsaved = () => open !== null && keyOf(open.form.value()) !== open.kept;

  /** 적던 것을 저장한다. 양식은 연 채로 둔다. 저장하는 사이에 더 적은 것도 저장한다. 못 했으면 false */
  async function save(always = false): Promise<boolean> {
    while (open && (always || unsaved())) {
      always = false;
      const at = open;
      const value = at.form.value();
      try {
        const done = await backend.savePurpose(value.kind, value.fields);
        if (open !== at) return true; // 그사이 양식을 닫았거나 다른 글을 열었다
        view = done.purpose;
        at.kept = keyOf(value);
        h.saved(done.status);
      } catch (e) {
        h.failed(`목적을 저장하지 못했습니다: ${String(e).replace(/^저장하지 못했습니다: /, "")}`);
        return false;
      }
    }
    return true;
  }

  function edit() {
    if (!view) return;
    // 이미 열려 있으면 다시 그리지 않는다. 적던 것이 지워진다
    if (!open) {
      const form = purposeForm(
        view,
        async () => {
          const at = open;
          if ((await save(true)) && open && open === at) close();
        },
        close,
      );
      open = { form, kept: keyOf(form.value()) };
      box.replaceChildren(form.el);
    }
    box.querySelector("textarea")?.focus();
  }

  /** 논문의 목적인가. 고른 종류나 직접 적은 종류("학위 논문")로 본다. 그 칸이 생기기 전의 논문도 */
  function paper(): boolean {
    if (!view) return false;
    const genre = view.fields.find(([k, t]) => k === GENRE && t.trim())?.[1];
    return genre ? genre.includes("논문") : view.kind === "paper";
  }

  return { show, edit, save, unsaved, paper };
}
