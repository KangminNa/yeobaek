// 닫기 시험: 앱이 창을 닫기 전에 close-requested를 보내면, 화면은 먼저 받았다고 답하고(close_ack),
// 쓴 것을 기록한 뒤 고친 글이면 묻지 않고 저장하고(save_doc) 닫는다(close_now).
// 고치지 않았으면 저장하지 않고 닫는다. 저장하지 못하면 묻는다: 취소면 닫지 않고(close_cancel) 글이 그대로 남는다.
// Tauri 백엔드는 가짜다. 실행: ui에서 `npm run dev`를 띄운 뒤 `node e2e/close.cjs`.
const { chromium } = require('playwright');
const assert = require('assert');

(async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
  page.on('pageerror', (e) => console.log('PAGE ERROR', e.message));
  await page.addInitScript(() => {
    window.__calls = [];
    window.__saveFails = false;
    const cbs = {};
    let id = 0;
    const now = { focus: [], hesitations: [], purpose: { has_topic: false, covered: [], missing: [], avoided: [] }, today: { typed: 0, doc_chars: 3 }, next: { weight: 0, threshold: 5, waiting_on: ['weight'] } };
    window.__close = () => {
      for (const c of window.__calls.filter((c) => c.cmd === 'plugin:event|listen' && c.args.event === 'close-requested'))
        cbs[c.args.handler]({ event: 'close-requested', id: 1, payload: null });
    };
    const status = { weight: 0, signals: 0, out_of_sync: false, now: null, cards: null };
    window.__TAURI_INTERNALS__ = {
      transformCallback: (cb) => ((cbs[++id] = cb), id),
      invoke: async (cmd, args) => {
        window.__calls.push({ cmd, args: JSON.parse(JSON.stringify(args ?? {})) });
        if (cmd === 'initial_path') return null;
        if (cmd === 'setup_view') throw '시험';
        if (cmd === 'plugin:event|listen') return 1;
        if (cmd === 'open_doc')
          return { review: { on: false, claims: [], waiting: 0 }, predictions: { open: [], hits: 0, missed: 0, recent: [] }, blocks: [], path: args.path, text: '서론.', now, cards: [], chat: { turns: [], previous: null, context: [] }, purpose: { kind: 'paper', fields: [], version: 0, layouts: { paper: [], essay: [] } } };
        if (cmd === 'save_doc') {
          if (window.__saveFails) throw '디스크가 가득 찼습니다';
          return status;
        }
        if (cmd === 'close_ack' || cmd === 'close_now' || cmd === 'close_cancel') return null;
        return status;
      },
    };
  });

  await page.goto('http://localhost:1420');
  await page.evaluate(() => window.yeobaek.openPath('/서재/글/첫 글/본문.txt'));
  const cmds = () => page.evaluate(() => window.__calls.map((c) => c.cmd).filter((c) => !c.startsWith('plugin:')));
  const reset = () => page.evaluate(() => (window.__calls = window.__calls.filter((c) => c.cmd === 'plugin:event|listen')));
  const after = async (cmd) => {
    await page.waitForFunction((cmd) => window.__calls.some((c) => c.cmd === cmd), cmd);
    return cmds();
  };

  // 1) 고치고 바로 닫는다(1초 모으기 전): 받았다 → 쓴 것 기록 → 저장 → 닫기
  await page.click('.cm-content');
  await page.keyboard.press('Control+End');
  await page.keyboard.type(' 닫기 직전 문장.');
  await reset();
  await page.evaluate(() => window.__close());
  const seq = await after('close_now');
  assert.deepStrictEqual(seq, ['close_ack', 'record_edits', 'save_doc', 'close_now'], seq.join(','));
  const saved = await page.evaluate(() => window.__calls.find((c) => c.cmd === 'save_doc').args.text);
  assert.strictEqual(saved, '서론. 닫기 직전 문장.');
  assert.strictEqual(await page.textContent('#saved'), '저장됨');

  // 2) 고치지 않았으면 저장 없이 닫는다
  await reset();
  await page.evaluate(() => window.__close());
  assert.deepStrictEqual(await after('close_now'), ['close_ack', 'close_now']);

  // 3) 저장하지 못하면 묻는다. 취소면 닫지 않고 글이 그대로 있다
  await page.keyboard.type(' 더.');
  await page.evaluate(() => (window.__saveFails = true));
  await reset();
  let asked = '';
  page.once('dialog', (d) => ((asked = d.message()), d.dismiss()));
  await page.evaluate(() => window.__close());
  const cancelled = await after('close_cancel');
  assert.ok(asked.includes('저장하지 못했습니다'), asked);
  assert.ok(!cancelled.includes('close_now'), cancelled.join(','));
  assert.ok((await page.evaluate(() => window.yeobaek.view.state.doc.toString())).endsWith(' 더.'));
  assert.strictEqual(await page.textContent('#saved'), '고침');
  assert.match(await page.textContent('#notice'), /디스크가 가득/);

  // 4) 다시 닫으며 "확인"이면 저장하지 않고 닫는다
  await reset();
  page.once('dialog', (d) => d.accept());
  await page.evaluate(() => window.__close());
  const forced = await after('close_now');
  assert.deepStrictEqual(forced.filter((c) => c.startsWith('close')), ['close_ack', 'close_now']);

  console.log('ALL OK');
  await browser.close();
})().catch((e) => {
  console.error(e);
  process.exit(1);
});
