// "모은 것" 시험: 자동 수집이 끝났다는 알림이 쓰는 중에 오면 패널을 건드리지 않고 다음 멈춤에 그린다.
// 멈춰 있을 때 오면 그때 그린다. 카드 글은 HTML로 해석되지 않고, 주소는 링크가 아니다. 실패 알림은 한 번만 보인다.
// Tauri 백엔드는 가짜다. 실행: ui에서 `npm run dev`를 띄운 뒤 `node e2e/cards.cjs [스크린샷 경로]`.
const { chromium } = require('playwright');
const assert = require('assert');

const CARD = {
  id: 'c1',
  kind: 'evidence',
  about: '가운데 정보',
  summary: '긴 문맥에서 가운데 정보가 덜 쓰인다는 자료입니다. <img src=x onerror="window.__xss=1">',
  sources: [{ title: 'Lost in the Middle', locator: 'https://arxiv.org/abs/2307.03172', quote: 'performance is often highest when relevant information occurs at the beginning or end' }],
  keywords: ['문맥'],
  anchor_text: '',
  status: 'new',
  trigger_reason: '{}',
  created_at_ms: 1,
};

(async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
  page.on('pageerror', (e) => console.log('PAGE ERROR', e.message));
  await page.addInitScript((card) => {
    window.__calls = [];
    window.__cards = [];
    const cbs = {};
    let id = 0;
    const now = { focus: [], hesitations: [], purpose: { has_topic: false, covered: [], missing: [], avoided: [] }, today: { typed: 0, doc_chars: 3 }, next: { weight: 0, threshold: 5, waiting_on: ['weight'] } };
    window.__emit = (payload) => {
      for (const c of window.__calls.filter((c) => c.cmd === 'plugin:event|listen' && c.args.event === 'collected'))
        cbs[c.args.handler]({ event: 'collected', id: 1, payload });
    };
    window.__TAURI_INTERNALS__ = {
      transformCallback: (cb) => ((cbs[++id] = cb), id),
      invoke: async (cmd, args) => {
        window.__calls.push({ cmd, args: JSON.parse(JSON.stringify(args ?? {})) });
        if (cmd === 'initial_path') return null;
        if (cmd === 'plugin:event|listen') return 1;
        if (cmd === 'list_cards') return window.__cards;
        if (cmd === 'predictions_view') return { open: [], hits: 0, missed: 0, recent: [] };
        if (cmd === 'open_doc')
          return { review: { on: false, claims: [], waiting: 0 }, predictions: { open: [], hits: 0, missed: 0, recent: [] }, blocks: [], path: args.path, text: '서론.', now, cards: [], chat: { turns: [], previous: null, context: [] }, purpose: { kind: 'paper', fields: [], version: 0, layouts: { paper: [], essay: [] } } };
        if (cmd === 'record_edits')
          return { weight: 1, signals: 0, out_of_sync: false, now: args.idle ? now : null, cards: args.idle ? window.__cards : null };
        return { weight: 0, signals: 0, out_of_sync: false, now: null, cards: null };
      },
    };
    window.__card = card;
  }, CARD);

  await page.goto('http://localhost:1420');
  await page.evaluate(() => window.yeobaek.openPath('/서재/글/첫 글/본문.txt'));
  assert.match(await page.textContent('#cards'), /출처를 확인한 것만/);
  const calls = (cmd) => page.evaluate((cmd) => window.__calls.filter((c) => c.cmd === cmd).length, cmd);

  // 1) 쓰는 중에 수집이 끝나면: 패널을 건드리지 않는다
  await page.evaluate(() => {
    window.__mutations = 0;
    new MutationObserver((m) => (window.__mutations += m.length)).observe(document.getElementById('panel'), {
      subtree: true, childList: true, characterData: true, attributes: true,
    });
  });
  await page.click('.cm-content');
  await page.keyboard.press('Control+End');
  await page.keyboard.type(' 모델은 위치 인코딩을', { delay: 60 });
  await page.evaluate(() => {
    window.__cards = [window.__card];
    window.__emit({ added: 1, error: null });
  });
  await page.keyboard.type(' 쓴다.', { delay: 60 });
  await page.waitForTimeout(300);
  assert.strictEqual(await page.evaluate(() => window.__mutations), 0, '쓰는 중 패널이 바뀌었다');
  assert.strictEqual(await calls('list_cards'), 0, '쓰는 중에는 카드를 읽지 않는다');

  // 2) 멈추면 그린다(record_edits가 카드를 함께 돌려준다)
  await page.waitForTimeout(5200);
  const text = await page.textContent('#cards');
  assert.match(text, /근거/);
  assert.match(text, /가운데 정보/);
  assert.match(text, /performance is often highest/);
  assert.match(text, /arxiv\.org\/abs\/2307\.03172/);
  assert.strictEqual(await page.$('#cards a'), null, '주소는 링크가 아니다');
  assert.strictEqual(await page.$('#cards img'), null, '카드 글은 HTML이 아니다');
  assert.strictEqual(await page.evaluate(() => window.__xss), undefined);

  // 3) 멈춰 있을 때 수집이 끝나면 바로 그린다. 실패 알림은 한 번만 보인다
  await page.evaluate(() => {
    window.__cards = [{ ...window.__card, id: 'c2', kind: 'counter', about: '반론 자료' }, window.__card];
    window.__emit({ added: 1, error: '자동 수집: 인증이 끊겼습니다. 다시 연결해 주세요' });
  });
  await page.waitForTimeout(300);
  assert.strictEqual(await calls('list_cards'), 1);
  assert.match(await page.textContent('#cards'), /반론 자료/);
  assert.match(await page.textContent('#notice'), /인증이 끊겼습니다/);
  if (process.argv[2]) await page.screenshot({ path: process.argv[2] });
  await page.click('.cm-content');
  await page.keyboard.type(' 더', { delay: 60 });
  await page.waitForTimeout(5500);
  assert.strictEqual(await page.textContent('#notice'), '', '알림은 한 번만');

  await browser.close();
  console.log('ALL OK');
})().catch((e) => { console.error(e); process.exit(1); });
