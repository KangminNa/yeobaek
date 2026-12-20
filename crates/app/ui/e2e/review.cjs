// 검토 보기 시험: 켜기 전에는 패널 "반박"도 여백의 점도 없다. 켜면 앱에 알리고(set_review), 받은 주장을
// 패널(반박 있음/견딘 주장, 반박 종류, 당신이 맞으려면)과 여백의 점(● ○), 문장의 옅은 밑줄로 보인다.
// 점을 누르면 패널의 그 주장으로 간다. 글은 HTML이 아니다. 검토가 쓰는 중에 끝나면 다음 멈춤에 그린다.
// 켠 것은 이 컴퓨터에 남아, 앱을 다시 켜도 그대로 앱에 알린다. 끄면 점과 여백 칸까지 빠진다.
// Tauri 백엔드는 가짜다. 실행: ui에서 `npm run dev`를 띄운 뒤 `node e2e/review.cjs [스크린샷 경로]`.
const { chromium } = require('playwright');
const assert = require('assert');

const TEXT = '긴 문맥에서 모델은 가운데 정보를 거의 쓰지 못한다. 그래서 중요한 정보는 늘 앞으로 옮겨야 한다.\n\n다음 문단은 아직 검토하지 않았다.';
const FIRST = '긴 문맥에서 모델은 가운데 정보를 거의 쓰지 못한다.';
const SECOND = '그래서 중요한 정보는 늘 앞으로 옮겨야 한다.';

(async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
  page.on('pageerror', (e) => console.log('PAGE ERROR', e.message));
  await page.addInitScript(({ TEXT, FIRST, SECOND }) => {
    window.__calls = [];
    const cbs = {};
    let id = 0;
    const now = { focus: [], hesitations: [], purpose: { has_topic: false, covered: [], missing: [], avoided: [] }, today: { typed: 0, doc_chars: 3 }, next: { weight: 0, threshold: 5, waiting_on: ['weight'] } };
    const at = (s) => [TEXT.indexOf(s), TEXT.indexOf(s) + s.length];
    const claims = [
      {
        hash: 'h1', sentence: FIRST, range: at(FIRST), holds: false,
        points: [
          { kind: 'alternative', text: '학습 데이터의 문서 길이 분포로도 설명됩니다. <img src=x onerror="window.__xss=1">' },
          { kind: 'overgeneralization', text: '모든 모델이 그런지는 보이지 않았습니다.' },
        ],
        conditions: ['위치만 바꾼 실험에서도 차이가 나야 합니다.'],
      },
      { hash: 'h2', sentence: SECOND, range: at(SECOND), holds: true, points: [], conditions: ['옮겨도 뜻이 바뀌지 않아야 합니다.'] },
    ];
    window.__appReview = false;
    window.__view = () => ({ on: window.__appReview, claims: window.__appReview ? window.__claims : [], waiting: window.__appReview ? 1 : 0 });
    window.__claims = claims;
    window.__emit = (event, payload) => {
      for (const c of window.__calls.filter((c) => c.cmd === 'plugin:event|listen' && c.args.event === event))
        cbs[c.args.handler]({ event, id: 1, payload });
    };
    window.__TAURI_INTERNALS__ = {
      transformCallback: (cb) => ((cbs[++id] = cb), id),
      invoke: async (cmd, args) => {
        window.__calls.push({ cmd, args: JSON.parse(JSON.stringify(args ?? {})) });
        if (cmd === 'initial_path') return null;
        if (cmd === 'plugin:event|listen') return 1;
        if (cmd === 'set_review') {
          window.__appReview = args.on;
          return window.__view();
        }
        if (cmd === 'review_view') return window.__view();
        if (cmd === 'open_doc')
          return { path: args.path, text: TEXT, now, cards: [], chat: { turns: [], previous: null, context: [] }, purpose: { kind: 'paper', fields: [], version: 0, layouts: { paper: [], essay: [] } }, review: window.__view(), predictions: { open: [], hits: 0, missed: 0, recent: [] }, blocks: [] };
        if (cmd === 'record_edits')
          return { weight: 1, signals: 0, out_of_sync: false, now: args.idle ? now : null, cards: args.idle ? [] : null, review: args.idle && window.__appReview ? window.__view() : null };
        return { weight: 0, signals: 0, out_of_sync: false, now: null, cards: null, review: null };
      },
    };
  }, { TEXT, FIRST, SECOND });

  await page.goto('http://localhost:1420');
  const calls = (cmd) => page.evaluate((cmd) => window.__calls.filter((c) => c.cmd === cmd), cmd);
  assert.strictEqual(await page.isHidden('#review-toggle'), true, '글을 열기 전에는 버튼이 없다');
  await page.evaluate(() => window.yeobaek.openPath('/서재/글/첫 글/본문.txt'));

  // 1) 꺼져 있으면: 패널 "반박"도 점도 여백 칸도 없다. 앱에 묻지도 않는다
  assert.strictEqual(await page.isVisible('#review-toggle'), true);
  assert.strictEqual(await page.isHidden('#review-section'), true);
  assert.strictEqual(await page.$('.cm-claim-gutter'), null);
  assert.strictEqual((await calls('set_review')).length, 0);

  // 2) 켜면: 앱에 알리고 받은 주장을 그린다
  await page.click('#review-toggle');
  await page.waitForSelector('.claim');
  assert.deepStrictEqual((await calls('set_review')).map((c) => c.args.on), [true]);
  assert.strictEqual(await page.getAttribute('#review-toggle', 'aria-pressed'), 'true');
  const items = await page.$$eval('.claim', (ls) => ls.map((l) => ({ verdict: l.querySelector('.verdict').textContent, quote: l.querySelector('blockquote').textContent, text: l.textContent })));
  assert.deepStrictEqual(items.map((i) => i.verdict), ['● 반박 있음', '○ 견딘 주장']);
  assert.deepStrictEqual(items.map((i) => i.quote), [FIRST, SECOND]);
  assert.match(items[0].text, /다른 설명 학습 데이터/);
  assert.match(items[0].text, /과한 일반화/);
  assert.match(items[0].text, /당신이 맞으려면 위치만 바꾼/);
  assert.match(await page.textContent('#review-status'), /반박 있음 1 · 견딘 주장 1 · 검토할 주장 1개/);
  assert.strictEqual(await page.$('#claims img'), null, '반박 글은 HTML이 아니다');
  assert.strictEqual(await page.evaluate(() => window.__xss), undefined);

  // 본문: 문장에 옅은 밑줄, 첫 줄(두 주장이 있는 문단)에 ● 하나. 본문 글은 그대로
  const marked = await page.$$eval('.cm-claim', (ls) => ls.map((l) => l.textContent));
  assert.deepStrictEqual(marked, [FIRST, SECOND]);
  const dots = await page.$$eval('.claim-dot', (ls) => ls.map((l) => l.textContent));
  assert.deepStrictEqual(dots, ['●']);
  assert.strictEqual(await page.evaluate(() => window.yeobaek.view.state.doc.toString()), TEXT);
  if (process.argv[2]) await page.screenshot({ path: process.argv[2] });

  // 3) 점을 누르면 패널의 그 주장(반박 있는 것부터)으로 간다
  await page.click('.claim-dot');
  assert.strictEqual(await page.getAttribute('.claim.picked', 'data-hash'), 'h1');

  // 4) 쓰는 중에 검토가 끝나면 패널을 건드리지 않고, 멈추면 그린다
  await page.click('.cm-content');
  await page.keyboard.press('Control+End');
  await page.keyboard.type(' 그렇게 본다', { delay: 60 });
  await page.evaluate(() => {
    window.__claims = window.__claims.map((c) => ({ ...c, holds: true, points: [] }));
    window.__emit('reviewed', { added: 1, error: null });
  });
  await page.keyboard.type('.', { delay: 60 });
  assert.strictEqual((await calls('review_view')).length, 0, '쓰는 중에는 읽지 않는다');
  assert.match(await page.textContent('#review-status'), /반박 있음 1/);
  await page.waitForTimeout(5200);
  assert.match(await page.textContent('#review-status'), /반박 있음 0 · 견딘 주장 2/);
  assert.deepStrictEqual(await page.$$eval('.claim-dot', (ls) => ls.map((l) => l.textContent)), ['○']);

  // 5) 앱을 다시 켜도 켠 그대로: 열 때 앱에 알린다
  assert.strictEqual(await page.evaluate(() => localStorage.getItem('yeobaek.review')), '1');
  await page.reload();
  await page.evaluate(() => window.yeobaek.openPath('/서재/글/첫 글/본문.txt'));
  await page.waitForSelector('.claim');
  assert.deepStrictEqual((await calls('set_review')).map((c) => c.args.on), [true]);
  assert.strictEqual(await page.isVisible('#review-section'), true);

  // 6) 끄면: 패널, 점, 밑줄, 여백 칸이 모두 빠진다
  await page.click('#review-toggle');
  await page.waitForSelector('#review-section', { state: 'hidden' });
  assert.deepStrictEqual((await calls('set_review')).map((c) => c.args.on), [true, false]);
  assert.strictEqual(await page.$('.cm-claim'), null);
  assert.strictEqual(await page.$('.cm-claim-gutter'), null);
  assert.strictEqual(await page.evaluate(() => localStorage.getItem('yeobaek.review')), '0');

  await browser.close();
  console.log('ALL OK');
})().catch((e) => { console.error(e); process.exit(1); });
