// e2e 시험이 함께 쓰는 준비: 브라우저를 띄우고 가짜 Tauri 백엔드의 바탕을 깐다.
// 시험은 addInitScript 안에서 `window.__fake.install(async (cmd, args) => …)`로 자기 명령의 답만 정한다.
// 이 폴더의 파일은 시험이 아니다(시험은 e2e/*.cjs).
const { chromium } = require('playwright');

/** `at`은 처음에 보일 옆 칸: { tab: 'talk' }, { drawer: true }(자료를 편 채) */
async function start({ width = 1280, height = 900, scale = 1, at = null } = {}) {
  const browser = await chromium.launch();
  // `npm run e2e`는 자기가 띄운 화면의 주소를 준다. 시험 하나만 node로 돌릴 때는 `npm run dev`의 주소
  const baseURL = process.env.YEOBAEK_UI ?? 'http://localhost:1420';
  const page = await browser.newPage({ viewport: { width, height }, deviceScaleFactor: scale, baseURL });
  // 화면에서 난 오류는 확인을 다 지나도 실패로 친다
  page.on('pageerror', (e) => {
    console.error('PAGE ERROR', e.message);
    process.exitCode = 1;
  });
  // 시험을 고치는 동안에는 짧게 기다린다
  if (process.env.YEOBAEK_WAIT) page.setDefaultTimeout(Number(process.env.YEOBAEK_WAIT));
  await page.addInitScript(fake);
  if (at) await page.addInitScript((at) => localStorage.getItem('yeobaek.side') ?? localStorage.setItem('yeobaek.side', JSON.stringify(at)), at);
  return { browser, page };
}

// 브라우저 안에서 돈다(바깥 변수를 쓸 수 없다)
function fake() {
  const callbacks = {};
  const listeners = [];
  let id = 0;
  const now = {
    focus: [], hesitations: [],
    purpose: { has_topic: false, covered: [], missing: [], avoided: [] },
    today: { typed: 0, doc_chars: 3 },
    next: { weight: 0, threshold: 5, waiting_on: ['weight'], hold: null },
  };
  // 진짜 창에서는 대화상자 플러그인이 confirm을 약속(Promise)으로 바꿔 놓아 그냥 부르면 늘 참이다. 쓰면 시험이 넘어지게 한다
  window.confirm = () => { throw new Error('confirm()은 앱에서 쓸 수 없다. backend.askUnsaved를 쓴다'); };
  /** 저장하지 못했다고 물을 때 줄 답: retry, leave, stay */
  window.__answer = 'stay';
  /** 글을 열 자리(동기화 폴더면 사본의 경로, 그만두면 null) */
  window.__place = (path) => path;
  /** 앱에 온 부탁 전부: { cmd, args } */
  window.__calls = [];
  /** 앱이 화면에 보내는 알림 */
  window.__emit = (event, payload) => {
    for (const l of listeners.filter((l) => l.event === event)) callbacks[l.handler]({ event, id: 1, payload });
  };
  window.__fake = {
    now,
    /** open_doc의 답. 아무것도 없는 논문에서 다른 것만 적는다 */
    opened: (args, differs) => ({
      path: args.path, title: args.path, text: '', now, cards: [], blocks: [],
      chat: { turns: [], previous: null, context: [] },
      purpose: { kind: 'paper', fields: [], version: 0, layouts: { paper: [], essay: [] } },
      review: { on: false, claims: [], waiting: 0 },
      predictions: { open: [], hits: 0, missed: 0, recent: [] },
      ...differs,
    }),
    /** 추천 칸의 답(suggest.rs SuggestView). 아직 추천이 없는 것에서 다른 것만 적는다 */
    suggested: (differs) => ({ done: null, newer: null, items: [], past: [], short: null, running: false, resting: null, ...differs }),
    install(answer) {
      window.__TAURI_INTERNALS__ = {
        transformCallback: (cb) => ((callbacks[++id] = cb), id),
        invoke: async (cmd, raw) => {
          const args = JSON.parse(JSON.stringify(raw ?? {}));
          window.__calls.push({ cmd, args });
          if (cmd === 'plugin:event|listen') return listeners.push(args);
          if (cmd === 'initial_path') return window.__initial ?? null;
          if (cmd === 'ask_unsaved') return window.__answer;
          if (cmd === 'place_doc') return window.__place(args.path);
          const out = await answer(cmd, args);
          if (cmd === 'list_cards' && !Array.isArray(out)) return [];
          if (cmd === 'predictions_view' && !out?.open) return { open: [], hits: 0, missed: 0, recent: [] };
          // 글을 열면 늘 읽는 두 칸은 시험이 정하지 않으면 빈 답
          if (cmd === 'suggest_view' && !out?.items) return window.__fake.suggested({});
          if (cmd === 'list_docs' && !Array.isArray(out)) return [];
          if (cmd === 'beside_view' && !out?.turns) return { on: false, turns: [], short: null, running: false, resting: null };
          if (cmd === 'spent_view' && !out?.rows) return { total: 0, cached: 0, rows: [], before: 0 };
          if (cmd === 'reading_view' && !out?.rows) return { done: null, rows: [], claims: [], unquoted: 0, fit: now.purpose, stale: false, chars: 0, min_chars: 200 };
          return out;
        },
      };
    },
  };
}

/** 옆 칸의 그 자리를 보이게 한다: along, talk, info는 탭, panel은 자료 */
async function side(page, id) {
  if (id !== 'panel') return page.click(`#tab-${id}`);
  if (await page.isHidden('#panel')) await page.click('#show-panel');
}

/** 접힌 묶음을 편다(now-section, purpose-section, predict-section, library, …). 있는 탭이나 자료부터 보인다 */
async function unfold(page, id) {
  await side(page, await page.$eval(`#${id}`, (e) => e.closest('.page').id));
  if (!(await page.$eval(`#${id} .fold`, (f) => f.open))) await page.click(`#${id} .fold > summary`);
}

/** 카드의 접어 둔 출처와 단추를 모두 편다 */
const more = (page, at = '#cards') => page.$$eval(`${at} .more`, (l) => l.forEach((d) => { d.open = true; }));

/** 막대의 메뉴(글 목록이나 메뉴)를 펴고 그 안의 단추를 누른다 */
async function menu(page, id) {
  const box = await page.$eval(id, (b) => b.closest('.menu').id);
  if (await page.isHidden(`#${box}`)) await page.click(`#${box}-open`);
  await page.click(id);
}

module.exports = { start, side, unfold, menu, more };
