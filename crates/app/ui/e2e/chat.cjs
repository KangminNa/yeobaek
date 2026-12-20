// 대화 시험: 다시 열면 지난 대화와 지난 세션이 보인다. 칸 아래 맥락 칩을 눌러 뺄 수 있고(목적은 못 뺀다),
// 뺀 항목이 ask에 실려 간다. 한글 조합 중 Enter는 보내지 않는다. 답을 기다리는 동안 "…"이 보인다.
// 물음·답 글은 HTML로 해석되지 않는다. 실패하면 물음을 칸에 남긴다.
// Tauri 백엔드는 가짜다. 실행: ui에서 `npm run dev`를 띄운 뒤 `node e2e/chat.cjs [스크린샷 경로]`.
const { chromium } = require('playwright');
const assert = require('assert');

(async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  page.on('pageerror', (e) => console.log('PAGE ERROR', e.message));
  await page.addInitScript(() => {
    window.__calls = [];
    window.__release = null;
    window.__fail = false;
    const cbs = {};
    let id = 0;
    const now = { focus: [], hesitations: [], purpose: { has_topic: false, covered: [], missing: [], avoided: [] }, today: { typed: 0, doc_chars: 3 }, next: { weight: 0, threshold: 5, waiting_on: ['weight'] } };
    const context = [
      { key: 'purpose', label: '목적', fixed: true },
      { key: 'near', label: '쓰는 곳 문단 2', fixed: false, ranges: [[7, 13], [15, 23]] },
      { key: 'hesitations', label: '망설인 곳 1', fixed: false },
      { key: 'history', label: '지난 대화 1', fixed: false },
      { key: 'previous', label: '지난 세션', fixed: false },
    ];
    const old = { id: 3, at: 1, question: '지난번 물음', items: [{ kind: 'gap', text: '지난번 답' }], blocked: 0, error: null, model: 'mock/echo', pending: false };
    const previous = {
      started_at: Date.UTC(2026, 11, 18, 1, 0), ended_at: Date.UTC(2026, 11, 18, 2, 30),
      summary: '412자 씀 · 문단 3개 완성 · 자료 2장 · 질문 1개', open_questions: ['지난번 물음'], focus: ['인코딩', '위치'],
    };
    window.__TAURI_INTERNALS__ = {
      transformCallback: (cb) => ((cbs[++id] = cb), id),
      invoke: async (cmd, args) => {
        window.__calls.push({ cmd, args: JSON.parse(JSON.stringify(args ?? {})) });
        if (cmd === 'initial_path') return null;
        if (cmd === 'plugin:event|listen') return 1;
        if (cmd === 'open_doc')
          return { review: { on: false, claims: [], waiting: 0 }, predictions: { open: [], hits: 0, missed: 0, recent: [] }, blocks: [], path: args.path, text: '첫 문단.\n\n둘째 문단.\n\n셋째 문단.', now, cards: [], chat: { turns: [old], previous, context }, purpose: { kind: 'paper', fields: [], version: 0, layouts: { paper: [], essay: [] } } };
        if (cmd === 'chat_view') return { turns: [old], previous, context };
        if (cmd === 'ask') {
          await new Promise((r) => (window.__release = r));
          if (window.__fail) throw '두뇌에 연결하지 못했습니다';
          return {
            id: 9, at: 2, question: args.question,
            items: [{ kind: 'evidence', text: '<img src=x onerror="window.__xss=1">근거 항목' }, { kind: 'check', text: '확인 항목' }],
            blocked: 1, error: null, model: 'mock/echo', pending: false,
          };
        }
        return { weight: 0, signals: 0, out_of_sync: false, now: null, cards: null };
      },
    };
  });

  await page.goto('http://localhost:1420');
  await page.evaluate(() => window.yeobaek.openPath('/서재/글/첫 글/본문.txt'));
  const calls = (cmd) => page.evaluate((cmd) => window.__calls.filter((c) => c.cmd === cmd), cmd);

  // 1) 다시 연 글: 지난 대화와 지난 세션이 이어진다
  assert.match(await page.textContent('#turns'), /지난번 물음[\s\S]*빈틈[\s\S]*지난번 답/);
  assert.strictEqual(await page.isVisible('#previous-section'), true);
  const prev = await page.textContent('#previous');
  assert.match(prev, /412자 씀/);
  assert.match(prev, /인코딩 · 위치/);
  assert.match(prev, /12월 18일/);

  // 2) 칸에 들어오면 쓴 것을 먼저 보내고 커서 기준으로 맥락을 다시 받는다
  await page.click('.cm-content');
  await page.keyboard.press('Control+End');
  await page.keyboard.type(' 더', { delay: 30 });
  await page.click('#question');
  await page.waitForTimeout(200);
  const order = await page.evaluate(() => window.__calls.map((c) => c.cmd).filter((c) => c === 'record_edits' || c === 'chat_view'));
  assert.deepStrictEqual(order.slice(-2), ['record_edits', 'chat_view'], '쓴 것을 먼저 보낸다');
  assert.strictEqual((await calls('chat_view')).at(-1).args.cursor, 23);
  // 칸에 있는 동안 맥락으로 가는 본문 문단이 표시된다(둘째, 셋째 줄)
  const marked = () => page.$$eval('.cm-context-line', (ls) => ls.map((l) => l.textContent));
  assert.deepStrictEqual(await marked(), ['둘째 문단.', '셋째 문단. 더']);

  // 3) 칩: 목적은 못 빼고, 망설인 곳은 뺄 수 있다
  assert.strictEqual(await page.isDisabled('.chip[data-key="purpose"]'), true);
  await page.click('.chip[data-key="hesitations"]');
  assert.strictEqual(await page.getAttribute('.chip[data-key="hesitations"]', 'aria-pressed'), 'false');
  assert.strictEqual((await marked()).length, 2, '다른 칩을 눌러도 표시는 그대로');
  await page.click('.chip[data-key="near"]');
  assert.deepStrictEqual(await marked(), [], '문단 칩을 빼면 표시도 빠진다');
  await page.click('.chip[data-key="near"]');
  assert.strictEqual((await marked()).length, 2);
  // 본문으로 돌아가면 표시를 끈다
  await page.click('.cm-content');
  await page.waitForTimeout(50);
  assert.deepStrictEqual(await marked(), []);
  assert.strictEqual(await page.evaluate(() => window.yeobaek.view.state.doc.toString()), '첫 문단.\n\n둘째 문단.\n\n셋째 문단. 더', '표시는 글을 바꾸지 않는다');
  await page.click('#question');
  await page.waitForTimeout(200);

  // 4) 조합 중 Enter와 Shift+Enter는 보내지 않는다
  await page.fill('#question', '근거가 <b>충분</b>해?');
  await page.evaluate(() =>
    document.getElementById('question').dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', isComposing: true, bubbles: true, cancelable: true })),
  );
  await page.focus('#question');
  await page.keyboard.press('Shift+Enter');
  await page.waitForTimeout(100);
  assert.strictEqual((await calls('ask')).length, 0, '조합 중 Enter, Shift+Enter로 보내지 않는다');
  assert.strictEqual(await page.inputValue('#question'), '근거가 <b>충분</b>해?\n');

  // 5) Enter로 보낸다: 뺀 항목이 함께 가고, 기다리는 동안 "…"
  await page.keyboard.press('Enter');
  await page.waitForTimeout(150);
  const sent = (await calls('ask')).at(-1).args;
  assert.strictEqual(sent.question, '근거가 <b>충분</b>해?');
  assert.deepStrictEqual(sent.exclude, ['hesitations']);
  assert.strictEqual(await page.isDisabled('#question'), true);
  assert.match(await page.textContent('#turns'), /충분<\/b>해\?…/);
  assert.strictEqual((await marked()).length, 2, '답을 기다리는 동안 표시가 남는다');
  assert.strictEqual(await page.$('#turns b'), null, '물음은 HTML이 아니다');
  await page.evaluate(() => window.__release());
  await page.waitForTimeout(200);
  const turns = await page.textContent('#turns');
  assert.match(turns, /근거 <img src=x[^]*근거 항목/);
  assert.match(turns, /확인 확인 항목/);
  assert.match(turns, /1개를 막았습니다/);
  assert.strictEqual(await page.$('#turns img'), null, '답은 HTML이 아니다');
  assert.strictEqual(await page.evaluate(() => window.__xss), undefined);
  assert.strictEqual(await page.inputValue('#question'), '', '보내면 칸을 비운다');
  assert.strictEqual(await page.getAttribute('.chip[data-key="hesitations"]', 'aria-pressed'), 'true', '뺀 항목은 다음 물음에 다시 들어간다');
  if (process.argv[2]) await page.screenshot({ path: process.argv[2] });

  // 6) 실패하면 알리고 물음을 칸에 남긴다
  await page.evaluate(() => (window.__fail = true));
  await page.fill('#question', '다시');
  await page.keyboard.press('Enter');
  await page.waitForTimeout(100);
  await page.evaluate(() => window.__release());
  await page.waitForTimeout(200);
  assert.match(await page.textContent('#turns'), /답을 받지 못했습니다: 두뇌에 연결하지 못했습니다/);
  assert.strictEqual(await page.inputValue('#question'), '다시');
  assert.strictEqual(await page.isDisabled('#question'), false);

  await browser.close();
  console.log('ALL OK');
})().catch((e) => { console.error(e); process.exit(1); });
