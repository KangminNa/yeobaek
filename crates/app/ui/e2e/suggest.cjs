// 다음에 쓸 것 시험: 누르면 추천과 근거를 보이고, 문단 근거를 누르면 본문의 그 문단을 고른다. 본문에 넣는 버튼은 없고 본문은 그대로다.
// 치우면 사라진다. "멈추면 저절로"는 켜진 채로 앱에 알리고, 끄면 다음에 켤 때도 꺼져 있다. 저절로 온 추천은 쓰는 중에는 그리지 않는다.
// 실패하면 알리고 지난 추천을 둔다. 바깥 글은 HTML이 아니다.
// Tauri 백엔드는 가짜다. 실행: ui에서 `npm run dev`를 띄운 뒤 `node e2e/suggest.cjs [스크린샷 경로]`.
const { chromium } = require('playwright');
const assert = require('assert');

const PARA = '그해 여름 골목은 유난히 더웠다.';
const TEXT = `느티나무가 베였다.\n\n${PARA}`;

(async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 1280, height: 1000 } });
  page.on('pageerror', (e) => console.log('PAGE ERROR', e.message));
  await page.addInitScript(({ TEXT, PARA }) => {
    window.__calls = [];
    const cbs = {};
    const events = {};
    let id = 0;
    const now = { focus: [], hesitations: [], purpose: { has_topic: false, covered: [], missing: [], avoided: [] }, today: { typed: 0, doc_chars: 3 }, next: { weight: 0, threshold: 5, waiting_on: ['weight'] } };
    const at = TEXT.indexOf(PARA);
    const item = (index, what) => ({
      event: 7, index, what, why: '더위의 원인을 짐작으로만 적었다',
      basis: [
        { kind: 'here', title: '', text: PARA, range: [at, at + PARA.length] },
        { kind: 'card', title: '가로수와 기온', text: '<img src=x onerror="window.__xss=1">', range: null },
      ],
    });
    window.__v = { done: null, items: [], short: '목적을 적거나 100자 넘게 쓰면 추천할 수 있습니다.' };
    window.__item = item;
    window.__emit = (name, payload) => (events[name] || []).forEach((h) => cbs[h]({ event: name, id: 1, payload }));
    window.__TAURI_INTERNALS__ = {
      transformCallback: (cb) => ((cbs[++id] = cb), id),
      invoke: async (cmd, args) => {
        window.__calls.push({ cmd, args: JSON.parse(JSON.stringify(args ?? {})) });
        const copy = () => JSON.parse(JSON.stringify(window.__v));
        if (cmd === 'plugin:event|listen') return (events[args.event] ||= []).push(args.handler), 1;
        if (cmd === 'initial_path') return null;
        if (cmd === 'suggest_view') return copy();
        if (cmd === 'suggest_now') {
          await new Promise((r) => setTimeout(r, 300));
          if (window.__fail) throw '두뇌를 쓸 수 없습니다: 연결 실패';
          window.__v = { done: { at: Date.UTC(2026, 11, 23), model: 'echo' }, items: [item(0, '그늘과 기온 차이 측정값'), item(1, '왜 하필 느티나무였나')], short: null };
          return copy();
        }
        if (cmd === 'dismiss_suggestion') {
          window.__v.items = window.__v.items.filter((i) => i.index !== args.index);
          return copy();
        }
        if (cmd === 'open_doc')
          return { path: args.path, text: TEXT, now, cards: [], chat: { turns: [], previous: null, context: [] }, purpose: { kind: 'essay', fields: [], version: 0, layouts: { paper: [], essay: [] } }, review: { on: false, claims: [], waiting: 0 }, predictions: { open: [], hits: 0, missed: 0, recent: [] }, blocks: [] };
        if (cmd === 'record_edits') return { weight: 1, signals: 0, out_of_sync: false, now: args.idle ? now : null, cards: null, review: null };
        if (cmd === 'set_review') return { on: false, claims: [], waiting: 0 };
        return null;
      },
    };
  }, { TEXT, PARA });
  await page.goto('http://localhost:1420');
  const calls = (cmd) => page.evaluate((cmd) => window.__calls.filter((c) => c.cmd === cmd), cmd);
  const doc = () => page.evaluate(() => window.yeobaek.view.state.doc.toString());
  const whats = () => page.$$eval('.suggest-what strong', (s) => s.map((x) => x.textContent));
  assert.ok(await page.isHidden('#suggest-section'));
  assert.deepStrictEqual((await calls('set_suggesting')).map((c) => c.args.on), [true]);
  await page.evaluate(() => window.yeobaek.openPath('/서재/글/첫 글/본문.txt'));

  // 짧으면 잠겨 있다
  await page.waitForFunction(() => /100자 넘게/.test(document.querySelector('#suggest').textContent));
  assert.ok(await page.isDisabled('#suggest-go'));
  assert.strictEqual((await calls('suggest_now')).length, 0);

  // 누르면 추천과 근거. 두 번 눌러도 한 번만 부른다
  await page.evaluate(() => { window.__v.short = null; });
  await page.click('.cm-content');
  await page.keyboard.press('Control+End');
  await page.keyboard.type('x');
  await page.waitForFunction(() => !document.querySelector('#suggest-go').disabled, null, { timeout: 8000 });
  await page.click('#suggest-go');
  assert.ok(await page.isDisabled('#suggest-go'));
  await page.waitForSelector('.suggestion');
  assert.strictEqual((await calls('suggest_now')).length, 1);
  assert.deepStrictEqual(await whats(), ['그늘과 기온 차이 측정값', '왜 하필 느티나무였나']);
  assert.match(await page.textContent('.suggest-basis'), /지금 문단.*모은 자료 가로수와 기온: <img src=x/);
  assert.strictEqual(await page.$('#suggest img'), null);
  assert.strictEqual(await page.evaluate(() => window.__xss), undefined);
  if (process.argv[2]) await page.screenshot({ path: process.argv[2] });

  // 근거를 누르면 그 문단. 본문은 그대로
  await page.click('.suggest-basis button');
  assert.strictEqual(await page.evaluate(() => { const s = window.yeobaek.view.state; return s.sliceDoc(s.selection.main.from, s.selection.main.to); }), PARA);
  assert.strictEqual(await doc(), `${TEXT}x`);

  await page.click('.suggestion button:has-text("치우기")');
  await page.waitForFunction(() => document.querySelectorAll('.suggestion').length === 1);
  assert.deepStrictEqual((await calls('dismiss_suggestion'))[0].args, { event: 7, index: 0 });

  // 저절로 온 추천: 쓰는 중에는 그대로, 멈추면 그린다
  await page.click('.cm-content');
  await page.keyboard.press('Control+End');
  await page.keyboard.type('y');
  await page.evaluate(() => { window.__v.items = [window.__item(2, '저절로 온 추천')]; window.__emit('suggested', { added: 1, error: null }); });
  await page.waitForTimeout(200);
  assert.deepStrictEqual(await whats(), ['왜 하필 느티나무였나']);
  await page.waitForFunction(() => document.querySelector('.suggest-what strong').textContent === '저절로 온 추천', null, { timeout: 8000 });

  // 실패: 알리고 지난 추천을 둔다
  await page.evaluate(() => { window.__fail = true; });
  await page.click('#suggest-go');
  await page.waitForFunction(() => /추천받지 못했습니다: 두뇌를/.test(document.body.textContent));
  await page.waitForFunction(() => document.querySelector('#suggest-go').textContent === '다시 추천받기');
  assert.ok(!(await page.isDisabled('#suggest-go')));
  assert.deepStrictEqual(await whats(), ['저절로 온 추천']);

  // 끄면 다음에 켤 때도 꺼져 있다
  await page.uncheck('#suggest-auto');
  await page.reload();
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === 'set_suggesting'));
  assert.deepStrictEqual((await calls('set_suggesting')).map((c) => c.args.on), [false]);
  await browser.close();
  console.log('ALL OK');
})().catch((e) => { console.error(e); process.exit(1); });
