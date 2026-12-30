// "미리 찾아 둔 자료" 시험: 두뇌가 예측한 다음 주제와 미리 찾은 카드는 접힌 채 보인다("모은 것"에는 없다).
// 그 주제를 쓰기 시작하고 멈추면 앱이 적중으로 판정해 카드가 "모은 것"으로 옮겨 가고, 적중률이 보인다.
// 멈춰 있을 때 수집이 끝나면 예측도 다시 읽는다. 주제와 카드 글은 HTML이 아니다.
// 검색 단추는 누를 때만, 보이는 낱말만 앱에 넘긴다.
// Tauri 백엔드는 가짜다. 실행: ui에서 `npm run dev`를 띄운 뒤 `node e2e/predict.cjs [스크린샷 경로]`.
const assert = require('assert');
const { start, unfold } = require('./lib/app.cjs');

const CARD = {
  id: 'c9',
  kind: 'definition',
  about: '위치 인코딩',
  summary: '절대 위치와 상대 위치 인코딩을 비교한 자료입니다. <img src=x onerror="window.__xss=1">',
  sources: [{ title: 'Position encodings', locator: 'https://arxiv.org/abs/2104.09864', quote: '' }],
  keywords: ['위치'],
  anchor_text: '',
  status: 'new',
  trigger_reason: '{"predict":1}',
  created_at_ms: 1,
};

(async () => {
  const { browser, page } = await start({ height: 800 });
  await page.addInitScript((card) => {
    const { now, opened } = window.__fake;
    const prediction = { id: 1, topic: '위치 인코딩 <b>굵게</b>', why: '목적에 있는데 아직 다루지 않았습니다.', terms: ['위치', '인코딩'], at: 1, cards: [card] };
    window.__state = { cards: [], predictions: { open: [prediction], hits: 0, missed: 0, recent: [] } };
    window.__hit = () => {
      window.__state = {
        cards: [card],
        predictions: { open: [], hits: 1, missed: 1, recent: [{ topic: '위치 인코딩', hit: true, at: 2, cards: 1 }, { topic: '평가 방법', hit: false, at: 1, cards: 0 }] },
      };
    };
    window.__fake.install(async (cmd, args) => {
      if (cmd === 'search_web' && window.__noBrowser) throw '브라우저를 열지 못했습니다';
      if (cmd === 'list_cards') return window.__state.cards;
      if (cmd === 'predictions_view') return window.__state.predictions;
      if (cmd === 'open_doc') return opened(args, { predictions: window.__state.predictions, text: '서론.' });
      if (cmd === 'record_edits')
        return { weight: 1, signals: 0, out_of_sync: false, now: args.idle ? now : null, cards: args.idle ? window.__state.cards : null, review: null, predictions: args.idle ? window.__state.predictions : null };
      return { weight: 0, signals: 0, out_of_sync: false, now: null, cards: null, review: null, predictions: null };
    });
  }, CARD);

  await page.goto('/');
  await page.evaluate(() => window.yeobaek.openPath('/서재/글/첫 글/본문.txt'));
  const calls = (cmd) => page.evaluate((cmd) => window.__calls.filter((c) => c.cmd === cmd).length, cmd);

  // 0) 묶음은 접혀 있고, 몇 가지인지만 제목 옆에 보인다
  await page.waitForFunction(() => document.querySelector('#predict-count').textContent === ' 1');
  assert.strictEqual(await page.isVisible('.prediction'), false);
  await unfold(page, 'predict-section');

  // 1) 예측: 주제, 까닭, 낱말이 보이고 카드는 접혀 있다. "모은 것"에는 없다
  await page.waitForSelector('.prediction');
  const p = await page.textContent('.prediction');
  assert.match(p, /위치 인코딩 <b>굵게<\/b>/, '주제는 글자 그대로');
  assert.match(p, /목적에 있는데 아직/);
  assert.deepStrictEqual(await page.$$eval('.prediction .terms .kind', (ls) => ls.map((l) => l.textContent)), ['위치', '인코딩']);
  assert.strictEqual(await page.textContent('.prediction summary'), '미리 찾은 자료 1');
  assert.strictEqual(await page.isVisible('.prediction .card'), false, '카드는 접혀 있다');
  assert.strictEqual(await page.$('#cards .card'), null);
  assert.strictEqual(await page.textContent('#predict-status'), '');
  await page.click('.prediction summary');
  assert.strictEqual(await page.isVisible('.prediction .card'), true, '누르면 펼친다');
  assert.match(await page.textContent('.prediction .card'), /arxiv\.org\/abs\/2104\.09864/);
  assert.strictEqual(await page.$('#predictions img, #predictions b, #predictions a'), null, '글은 HTML이 아니다');
  assert.strictEqual(await page.evaluate(() => window.__xss), undefined);
  // 1-1) 검색 단추: 주제 낱말이 글자 그대로 간다. 누르기 전에는 가지 않고, 화면은 그대로다. 못 열면 알린다
  const asked = () => page.evaluate(() => window.__calls.filter((c) => c.cmd === 'search_web').map((c) => c.args.words));
  assert.deepStrictEqual(await asked(), []);
  const url = page.url();
  await page.click('.prediction .web-search');
  assert.deepStrictEqual(await asked(), ['위치 인코딩 <b>굵게</b>']);
  assert.strictEqual(page.url(), url);
  await page.evaluate(() => {
    window.__noBrowser = true;
  });
  await page.click('.prediction .web-search');
  await page.waitForFunction(() => /브라우저를 열지 못했습니다/.test(document.getElementById('notice').textContent));

  if (process.argv[2]) await page.screenshot({ path: process.argv[2] });

  // 2) 그 주제를 쓰고 멈추면: 적중. 카드는 "모은 것"으로, 적중률이 보인다
  await page.click('.cm-content');
  await page.keyboard.press('Control+End');
  await page.evaluate(() => window.__hit());
  await page.keyboard.type('\n\n다음은 위치 인코딩을 본다.', { delay: 40 });
  await page.waitForTimeout(5200);
  assert.match(await page.textContent('#cards'), /절대 위치와 상대 위치/);
  assert.strictEqual(await page.$('.prediction'), null);
  assert.strictEqual(await page.textContent('#predict-count'), '');
  assert.match(await page.textContent('#predictions'), /미리 찾아 둡니다/);
  assert.strictEqual(await page.textContent('#predict-status'), '짐작이 맞은 횟수 1/2 · 최근: 위치 인코딩 맞음');

  // 3) 멈춰 있을 때 수집이 끝나면 예측도 다시 읽는다
  const before = await calls('predictions_view');
  await page.evaluate(() => {
    window.__state.predictions = { ...window.__state.predictions, open: [{ id: 2, topic: '평가 지표', why: '결론에 필요합니다.', terms: ['평가', '지표'], at: 3, cards: [] }] };
    window.__emit('collected', { added: 1, error: null });
  });
  await page.waitForTimeout(300);
  assert.strictEqual(await calls('predictions_view'), before + 1);
  assert.match(await page.textContent('.prediction'), /평가 지표/);
  assert.match(await page.textContent('.prediction'), /아직 찾은 자료가 없습니다/);

  // 4) 빗나가면 찾아 둔 자료가 어디로 갔는지 말한다
  await page.evaluate(() => {
    window.__state.predictions = { open: [], hits: 1, missed: 2, recent: [{ topic: '평가 지표', hit: false, at: 4, cards: 2 }] };
    window.__emit('collected', { added: 0, error: null });
  });
  await page.waitForFunction(() => /평가 지표 빗나감/.test(document.getElementById('predict-status').textContent));
  assert.strictEqual(await page.textContent('#predict-status'), '짐작이 맞은 횟수 1/3 · 최근: 평가 지표 빗나감 · 찾아 둔 자료 2개는 자료 맨 아래로 옮겼습니다');

  await browser.close();
  console.log('ALL OK');
})().catch((e) => { console.error(e); process.exit(1); });
