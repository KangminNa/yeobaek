// 옆 칸의 묶음 가운데 늘 볼 것이 아닌 것(미리 찾아 둔 자료, 서재, 독자의 눈으로, 이 글에 쓴 토큰, 지난번 작업)은 제목만 보이게 접어 둔다.
// 편 것은 이 컴퓨터(localStorage)에 남아 다음에 열 때도 그대로다.

const KEY = "yeobaek.folds";
/** 처음부터 펴 두는 것 */
const FIRST = ["purpose-section", "now-section"];

export function createFolds(panel: HTMLElement) {
  const folds = [...panel.querySelectorAll<HTMLDetailsElement>("details.fold")];
  const id = (f: HTMLDetailsElement) => f.closest("section")!.id;
  let open: unknown = FIRST;
  try {
    open = JSON.parse(localStorage.getItem(KEY) ?? JSON.stringify(FIRST));
  } catch {
    // 읽지 못하면 모두 접는다
  }
  for (const f of folds) {
    f.open = Array.isArray(open) && open.includes(id(f));
    f.addEventListener("toggle", () => localStorage.setItem(KEY, JSON.stringify(folds.filter((o) => o.open).map(id))));
  }
}
