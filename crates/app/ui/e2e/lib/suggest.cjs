// 추천 칸 시험이 함께 쓰는 가짜 앱. 편집으로 본문 사본을 따라가고, 넣을 자리와 "본문에 넣음"을 그 사본에서 찾는다(suggest.rs처럼).
// 시험은 window.__t를 고쳐 다음 답을 정한다.
const { start } = require('./app.cjs');

const HERE = '그해 여름 골목은 유난히 더웠다. 나무가 없어서 그랬을 것이다.';
const TEXT = `느티나무가 베였다.\n\n${HERE}\n\n구청에 전화를 걸었다.`;
const SHADE = '짐작만은 아닐 수 있다. 그늘은 2.3도 낮았다[1]. [평상에 앉아 있던 사람]도 알고 있었을 것이다.\n\n[1] 가로수와 기온, https://a.example/1';
const CALL = '전화를 끊고 나서도 나는 한참 서 있었다.';

function fake({ TEXT, HERE, SHADE, CALL }) {
  const { now, opened, suggested } = window.__fake;
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  const version = (text, make, more) => ({
    what: '그늘과 기온 차이', why: '더위의 원인을 짐작으로만 적었습니다', text, make, after: HERE,
    basis: [
      { kind: 'here', title: '', text: HERE },
      { kind: 'card', title: '가로수와 기온', text: '<img src=x onerror="window.__xss=1">', card: 'c1' },
    ],
    ...more,
  });
  const t = (window.__t = {
    doc: TEXT, short: null, running: false, resting: null,
    /** 받은 추천의 묶음, 오래된 것부터: { event, at, items } */
    batches: [],
    /** 두뇌가 답하는 데 걸리는 시간 */
    ms: 150,
    /** 추천 칸을 다시 받는 데 걸리는 시간 */
    slow: 0,
    /** 저장하지 못한다 */
    full: false,
    /** 다음 부름은 이 까닭으로 실패한다 */
    fail: '',
    version,
    /** 묶음 하나가 왔다(앱이 기록한 것). 화면에 알리는 것은 arrive */
    put: (items) => t.batches.push({ event: 7 + t.batches.length, at: Date.now(), items: items.map((s) => ({ versions: [...s.versions] })) }),
    /** 저절로 온 추천 */
    arrive(what) {
      t.running = false;
      t.put([{ versions: [version('새 추천 글이다.', 300 + t.batches.length, { what })] }]);
      window.__emit('suggested', { added: 1, error: null });
    },
    /** 다음에 누르면 오는 추천 */
    next: [
      { versions: [version(SHADE, 100)] },
      { versions: [version(CALL, 101, { what: '전화를 끊은 뒤', why: '그다음이 없습니다', after: '구청에 전화를 걸었다.', basis: [{ kind: 'purpose', title: '하고 싶은 말', text: '나무는 시설이다' }] })] },
      { versions: [version('', null, { what: '평상의 이웃들', why: '이웃 이야기가 없습니다', after: null })] },
    ],
  });
  const range = (text) => {
    const at = text ? t.doc.indexOf(text) : -1;
    return at < 0 ? null : [at, at + text.length];
  };
  const items = (b) => b.items.map((s, index) => ({
    event: b.event, index,
    placed: s.versions.some((v) => v.text && t.doc.includes(v.text)),
    off: !!s.off,
    versions: s.versions.map((v) => ({
      ...v, after: range(v.after), tail: range(v.after) ? v.after : '',
      basis: v.basis.map((b) => ({ card: null, ...b, range: b.kind === 'here' || b.kind === 'paragraph' ? range(b.text) : null })),
    })),
  }));
  const view = (shown) => {
    const all = t.batches;
    const found = all.findIndex((b) => b.event === shown);
    const at = found < 0 ? all.length - 1 : found;
    const now = all[at];
    return JSON.parse(JSON.stringify(suggested({
      done: now ? { event: now.event, at: now.at, brain: 'mock', model: 'echo' } : null,
      newer: at < all.length - 1 ? all.at(-1).at : null,
      items: now ? items(now) : [],
      past: all.slice(0, Math.max(at, 0)).reverse().flatMap(items).filter((s) => !s.placed),
      short: t.short, running: t.running, resting: t.resting,
    })));
  };
  const spot = ({ event, index }) => t.batches.find((b) => b.event === event).items[index];
  const answer = async () => {
    await wait(t.ms);
    if (t.fail) throw t.fail;
  };
  const card = {
    id: 'c1', kind: 'evidence', about: '그늘의 기온', summary: '재어 본 값', status: 'new', keywords: [], anchor_text: '', trigger_reason: '', created_at_ms: 0,
    sources: [{ title: '가로수와 기온', locator: 'https://a.example/1', quote: '그늘은 2.3도 낮았다' }],
  };
  window.__fake.install(async (cmd, args) => {
    if (cmd === 'suggest_view') {
      if (t.slow) await wait(t.slow);
      return view(args.shown);
    }
    if (cmd === 'suggest_now') {
      await answer();
      return void t.put(t.next);
    }
    if (cmd === 'rewrite_suggestion') {
      await answer();
      const s = spot(args);
      return void s.versions.push({ ...s.versions[args.version], text: `다시 쓴 글이다(${args.ask || '다르게'}).`, make: 200 + s.versions.length });
    }
    if (cmd === 'dismiss_suggestion') return void (spot(args).off = args.off);
    if (cmd === 'record_edits') {
      for (const e of args.edits) t.doc = t.doc.slice(0, e.pos) + e.inserted + t.doc.slice(e.pos + e.deleted.length);
      return { weight: 1, signals: 0, out_of_sync: false, now: args.idle ? now : null, cards: args.idle ? [card] : null, review: null };
    }
    if (cmd === 'save_doc' && t.full) throw '저장하지 못했습니다: 디스크가 가득 찼습니다';
    if (cmd === 'open_doc') {
      t.doc = TEXT;
      return opened(args, { text: TEXT, cards: [card], purpose: { kind: 'essay', fields: [], version: 0, layouts: { paper: [], essay: [] } } });
    }
    if (cmd === 'set_review') return { on: false, claims: [], waiting: 0 };
    return null;
  });
}

/** 가짜 앱을 깔고 글을 연다. `setup`은 화면이 뜨기 전에 브라우저 안에서 돈다 */
async function openSuggest(size, setup) {
  const { browser, page } = await start(size);
  page.setDefaultTimeout(9000);
  await page.addInitScript(fake, { TEXT, HERE, SHADE, CALL });
  if (setup) await page.addInitScript(setup);
  await page.goto('/');
  const at = {
    browser, page,
    calls: (cmd) => page.evaluate((cmd) => window.__calls.filter((c) => c.cmd === cmd).map((c) => c.args), cmd),
    doc: () => page.evaluate(() => window.yeobaek.view.state.doc.toString()),
    /** 본문에서 고른 글 */
    picked: () => page.evaluate(() => window.yeobaek.view.state.sliceDoc(window.yeobaek.view.state.selection.main.from, window.yeobaek.view.state.selection.main.to)),
    /** 추천의 이름, 차례로 */
    whats: () => page.$$eval('#suggest .suggest-what', (s) => s.map((x) => x.textContent)),
    status: () => page.textContent('#suggest-status'),
    /** `n`번째 추천(0부터) 안의 것 */
    of: (n, inside = '') => `#suggest > .suggestion:nth-child(${n + 1}) ${inside}`,
    open: (path = '/서재/글/첫 글/본문.txt') => page.evaluate((p) => window.yeobaek.openPath(p), path),
    /** `n`번째 추천이 접혀 있으면 "추천 이유와 고치기"까지 편다 */
    async expand(n) {
      for (const s of ['> details', '.more']) {
        const open = await page.$eval(at.of(n), (li, s) => li.querySelector(`:scope ${s}`)?.open, s);
        if (open === false) await page.click(at.of(n, `${s} > summary`));
      }
    },
    /** 추천을 받아 그려질 때까지 기다린다 */
    async receive() {
      await page.click('#suggest-go');
      await page.waitForSelector('#suggest .suggestion');
    },
  };
  await at.open();
  await page.waitForSelector('#suggest-go:not([hidden])');
  return at;
}

module.exports = { openSuggest, TEXT, HERE, SHADE, CALL };
