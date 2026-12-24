// 검토 보기(켰을 때만): 앱이 멈출 때 주장을 검토하고, 반박 있는 주장(●)과 견딘 주장(○)을 여백의 점과 패널 "반박"에 보인다.
// 켜고 끈 것은 이 컴퓨터(localStorage)에 남아 다음에 열 때도 그대로다.

import * as backend from "./backend";
import { $, type Desk } from "./desk";
import { renderReview } from "./panel";
import { claimMarks, setClaimMarks } from "./review-mark";

export function createReview(d: Desk) {
  /** 검토 보기를 켰다. 이 컴퓨터에 남긴다 */
  const REVIEW_KEY = "yeobaek.review";
  let reviewing = localStorage.getItem(REVIEW_KEY) === "1";
  const claims = claimMarks((hash) => pickClaim(hash));

  /** 검토 보기를 그린다: 패널 "반박"과 여백의 점. 끄면 둘 다 지운다 */
  function show(v: backend.ReviewView) {
    $("review-section").hidden = !v.on;
    $("review-toggle").setAttribute("aria-pressed", String(v.on));
    if (v.on) renderReview($("claims"), $("review-status"), v);
    d.view.dispatch({ effects: setClaimMarks.of(v.on ? v.claims.map((c) => ({ hash: c.hash, range: c.range, holds: c.holds })) : []) });
  }

  async function toggle() {
    if (!d.opened()) return;
    reviewing = !reviewing;
    localStorage.setItem(REVIEW_KEY, reviewing ? "1" : "0");
    claims.toggle(d.view, reviewing);
    try {
      await d.flush(); // 쓴 것까지 보고 고르게
      show(await backend.setReview(reviewing));
    } catch (e) {
      d.notice(`검토 보기를 바꾸지 못했습니다: ${e}`);
    }
  }

  /** 여백의 점을 누르면 패널의 그 주장으로 간다 */
  function pickClaim(hash: string) {
    const li = [...$("claims").querySelectorAll<HTMLElement>(".claim")].find((l) => l.dataset.hash === hash);
    if (!li) return;
    d.show("panel");
    $("claims").querySelectorAll(".picked").forEach((l) => l.classList.remove("picked"));
    li.classList.add("picked");
    li.scrollIntoView({ block: "nearest" });
  }

  $("review-toggle").addEventListener("click", () => void toggle());

  return {
    /** 편집기에 넣는 것(여백의 점) */
    extension: () => claims.extension(reviewing),
    on: () => reviewing,
    show,
    /** 글을 열었다. 앱을 새로 켰으면 앱은 아직 검토 보기를 모른다: 이 컴퓨터에 남긴 대로 맞춘다 */
    async load(v: backend.ReviewView) {
      $("review-toggle").hidden = false;
      show(v.on === reviewing ? v : await backend.setReview(reviewing));
    },
  };
}
