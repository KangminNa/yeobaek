// 자동 저장 시험: 입력이 4초 멈추면 멈춤을 알린 뒤(record_edits idle) 고친 글을 저장한다(save_doc).
// 고치지 않았으면 저장하지 않는다. 저장하는 사이에 더 쓰면 "고침"이 그대로 남고, 다음 멈춤에 그 글까지 저장한다.
// 한글 조합 중이면 건너뛴다. 저장하지 못하면 알리고 "고침"을 둔다.
// Tauri 백엔드는 가짜다. 실행: ui에서 `npm run dev`를 띄운 뒤 `node e2e/autosave.cjs`.
const { chromium } = require('playwright');
const assert = require('assert');

(async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
  page.on('pageerror', (e) => console.log('PAGE ERROR', e.message));
  await page.addInitScript(() => {
    window.__calls = [];
    window.__saveDelay = 0;
    window.__saveFails = false;
    const cbs = {};
    let id = 0;
    const now = { focus: [], hesitations: [], purpose: { has_topic: false, covered: [], missing: [], avoided: [] }, today: { typed: 0, doc_chars: 3 }, next: { weight: 0, threshold: 5, waiting_on: ['weight'] } };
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
          await new Promise((r) => setTimeout(r, window.__saveDelay));
          if (window.__saveFails) throw '디스크가 가득 찼습니다';
          return status;
        }
        if (cmd === 'record_edits') return { ...status, now: args.idle ? now : null };
        return status;
      },
    };
  });

  await page.goto('http://localhost:1420');
  await page.evaluate(() => window.yeobaek.openPath('/서재/글/첫 글/본문.txt'));
  const saves = () => page.evaluate(() => window.__calls.filter((c) => c.cmd === 'save_doc').map((c) => c.args.text));
  const saved = () => page.textContent('#saved');

  // 1) 열기만 하고 멈추면 저장하지 않는다
  await page.waitForTimeout(5500);
  assert.deepStrictEqual(await saves(), []);

  // 2) 쓰고 멈추면 멈춤을 알린 다음 저장한다
  await page.click('.cm-content');
  await page.keyboard.press('Control+End');
  await page.keyboard.type(' 첫 문장.');
  assert.strictEqual(await saved(), '고침');
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === 'save_doc'), null, { timeout: 8000 });
  assert.deepStrictEqual(await saves(), ['서론. 첫 문장.']);
  const order = await page.evaluate(() => window.__calls.map((c) => (c.cmd === 'record_edits' ? `record:${c.args.idle}` : c.cmd)).filter((c) => c === 'record:true' || c === 'save_doc'));
  assert.deepStrictEqual(order.slice(-2), ['record:true', 'save_doc'], '멈춤을 알린 뒤 저장한다');
  await page.waitForFunction(() => document.getElementById('saved').textContent === '저장됨');

  // 3) 저장하는 사이에 더 쓰면 "고침"이 남고, 다음 멈춤에 저장한다
  await page.evaluate(() => (window.__saveDelay = 1500));
  await page.keyboard.type(' 둘째.');
  await page.waitForFunction(() => window.__calls.filter((c) => c.cmd === 'save_doc').length === 2, null, { timeout: 8000 });
  await page.keyboard.type(' 셋째.');
  await page.waitForTimeout(1800); // 느린 저장이 끝남
  assert.strictEqual(await saved(), '고침', '저장 뒤에 쓴 글이 있으면 고침');
  await page.evaluate(() => (window.__saveDelay = 0));
  await page.waitForFunction(() => window.__calls.filter((c) => c.cmd === 'save_doc').length === 3, null, { timeout: 8000 });
  assert.strictEqual((await saves()).at(-1), '서론. 첫 문장. 둘째. 셋째.');
  await page.waitForFunction(() => document.getElementById('saved').textContent === '저장됨');

  // 4) 저장하지 못하면 알리고 "고침"을 둔다
  await page.evaluate(() => (window.__saveFails = true));
  await page.keyboard.type(' 넷째.');
  await page.waitForFunction(() => document.getElementById('notice').textContent.includes('디스크가 가득'), null, { timeout: 8000 });
  assert.strictEqual(await saved(), '고침');

  // 5) 한글 조합 중이면 건너뛴다(조합이 끝나지 않은 채 멈춤)
  await page.evaluate(() => (window.__saveFails = false));
  const before = (await saves()).length;
  const cdp = await page.context().newCDPSession(page);
  await cdp.send('Input.imeSetComposition', { text: 'ㄷ', selectionStart: 1, selectionEnd: 1 });
  await page.waitForTimeout(5500);
  assert.strictEqual(await page.evaluate(() => window.yeobaek.view.composing), true);
  assert.strictEqual((await saves()).length, before, '조합 중에는 저장하지 않는다');
  await cdp.send('Input.insertText', { text: '다' });
  await page.keyboard.type('.');
  await page.waitForFunction((n) => window.__calls.filter((c) => c.cmd === 'save_doc').length > n, before, { timeout: 8000 });
  assert.ok((await saves()).at(-1).endsWith(' 넷째.다.'), (await saves()).at(-1));

  console.log('ALL OK');
  await browser.close();
})().catch((e) => {
  console.error(e);
  process.exit(1);
});
