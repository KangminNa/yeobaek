// 정보 칸을 읽는 동안 새 자료가 와도 읽던 카드는 제자리에 있고, 펼친 예측은 펼친 채이며, 고른 글과 누르던 단추가 살아 있다.
// 읽고 있지 않으면(맨 위이고 마우스도 안 움직였으면) 새 자료가 맨 위에 보인다.
// Tauri 백엔드는 가짜다. 실행: ui에서 `npm run dev`를 띄운 뒤 `node e2e/hold.cjs [스크린샷 경로]`.
const assert = require('assert');
const { start, side, unfold, more } = require('./lib/app.cjs');

const card = (id) => ({
  id, kind: 'evidence', about: `자료 ${id}`, summary: `${id}의 요약입니다. 두 줄쯤 되는 글이라 카드마다 높이가 있습니다.`,
  sources: [{ title: '논문', locator: `https://arxiv.org/abs/${id}`, quote: 'a quoted sentence' }],
  keywords: [], anchor_text: '', status: 'new', trigger_reason: '{}', created_at_ms: 1,
});
const guess = (id, ids) => ({ id, topic: `주제 ${id}`, why: '아직 다루지 않았습니다.', terms: ['낱말'], at: 1, cards: ids.map(card) });
const view = (open) => ({ open, hits: 0, missed: 0, recent: [] });

(async () => {
  const { browser, page } = await start({ height: 700 });
  await page.addInitScript(() => {
    const { now, opened } = window.__fake;
    window.__cards = [];
    window.__guesses = { open: [], hits: 0, missed: 0, recent: [] };
    window.__fake.install(async (cmd, args) => {
      if (cmd === 'list_cards') return structuredClone(window.__cards);
      if (cmd === 'predictions_view') return structuredClone(window.__guesses);
      if (cmd === 'open_doc') return opened(args, { text: '서론.' });
      if (cmd === 'record_edits' && args.idle && window.__late) {
        // 앱이 멈춤에 답하는 사이 서재에서 새 카드가 나왔다: 답에는 아직 없다
        const cards = structuredClone(window.__cards);
        window.__cards = [window.__late, ...cards];
        window.__late = null;
        window.__emit('collected', { added: 1, error: null });
        await new Promise((r) => setTimeout(r, 100));
        return { weight: 0, signals: 0, out_of_sync: false, now, cards, review: null, predictions: null };
      }
      return { weight: 0, signals: 0, out_of_sync: false, now: args.idle ? now : null, cards: null, review: null, predictions: null };
    });
  });
  await page.goto('/');
  await page.mouse.move(5, 5);
  await page.evaluate(() => window.yeobaek.openPath('/서재/글/첫 글/본문.txt'));
  await side(page, 'panel');
  await page.mouse.move(5, 5);
  await page.evaluate(() => window.yeobaek.view.focus());
  const come = async (cards, open) => {
    await page.evaluate(([c, g]) => { window.__cards = c; window.__guesses = g; window.__emit('collected', { added: 1, error: null }); }, [cards.map(card), view(open)]);
    await page.waitForTimeout(150);
  };
  const top = (sel) => page.$eval(sel, (e) => (e.querySelector('p') ?? e).getBoundingClientRect().top);
  // 화면은 1px 단위로만 구른다
  const stays = async (sel, was, what) => assert.ok(Math.abs((await top(sel)) - was) <= 1, `${what}: ${was} → ${await top(sel)}`);
  const scrolled = () => page.$eval('#panel', (e) => e.scrollTop);

  // 1) 읽고 있지 않으면 새 자료가 보인다
  await come(['a1', 'a2', 'a3', 'a4'], [guess(1, ['p1', 'p2'])]);
  await come(['a0', 'a1', 'a2', 'a3', 'a4'], [guess(1, ['p1', 'p2'])]);
  assert.strictEqual(await scrolled(), 0);
  assert.strictEqual(await page.$eval('#cards .card', (e) => e.dataset.id), 'a0');

  // 2) 맨 위라도 그 칸에서 마우스를 움직였으면 읽던 카드가 제자리다
  await page.hover('#cards [data-id="a0"]');
  const first = await top('#cards [data-id="a0"]');
  await come(['n1', 'a0', 'a1', 'a2', 'a3', 'a4'], [guess(1, ['p1', 'p2'])]);
  await stays('#cards [data-id="a0"]', first, '맨 위에서 읽던 카드');
  assert.ok((await scrolled()) > 0);

  // 3) 굴려서 읽던 카드도 제자리고, 고른 글과 펴 둔 출처도 그대로다
  await more(page);
  await page.$eval('#cards [data-id="a2"]', (e) => { document.activeElement.blur(); e.scrollIntoView(); getSelection().selectAllChildren(e.querySelector('.url')); });
  await page.mouse.move(5, 5);
  const mid = await top('#cards [data-id="a2"]');
  await come(['n3', 'n2', 'n1', 'a0', 'a1', 'a2', 'a3', 'a4'], [guess(1, ['p1', 'p2'])]);
  await stays('#cards [data-id="a2"]', mid, '굴려서 읽던 카드');
  assert.strictEqual(await page.evaluate(() => getSelection().anchorNode.closest?.('.url') && getSelection().anchorNode.closest('.card').dataset.id), 'a2', '고른 글');
  assert.ok(await page.isVisible('#cards [data-id="a2"] .url'), '펴 둔 출처');

  // 4) 펼친 예측: 같은 것이 와도, 자료가 늘어도 펼친 채다. 펼치지 않은 것은 접힌 채다
  await unfold(page, 'predict-section');
  await page.click('.prediction summary');
  const all = ['n3', 'n2', 'n1', 'a0', 'a1', 'a2', 'a3', 'a4'];
  const open = () => page.$$eval('.prediction', (ps) => ps.map((p) => !!p.querySelector('details').open));
  await come(all, [guess(1, ['p1', 'p2'])]);
  assert.deepStrictEqual(await open(), [true]);
  await page.$eval('.prediction [data-id="p2"]', (e) => e.scrollIntoView());
  const p2 = await top('.prediction [data-id="p2"]');
  await come(['n4', ...all], [guess(1, ['p0', 'p1', 'p2']), guess(2, ['q1'])]);
  assert.deepStrictEqual(await open(), [true, false]);
  await stays('.prediction [data-id="p2"]', p2, '예측 안에서 읽던 카드');
  if (process.argv[2]) await page.screenshot({ path: process.argv[2] });

  // 5) 예측이 맞아 카드가 "모은 것"으로 옮겨 가면 읽던 카드를 따라간다
  await come(['p0', 'p1', 'p2', 'n4', ...all], [guess(2, ['q1'])]);
  await stays('#cards [data-id="p2"]', p2, '옮겨 간 카드');

  // 6) 단추를 누르고 있는 사이에 오면 뗀 뒤에 그린다. 누른 것은 이루어진다
  await more(page, '#cards [data-id="p2"]');
  const box = await (await page.$('#cards [data-id="p2"] .source-open')).boundingBox();
  await page.mouse.move(box.x + 5, box.y + 5);
  await page.mouse.down();
  await come(['z1'], []);
  assert.ok(await page.$('#cards [data-id="p2"]'), '누르는 동안 그리지 않는다');
  await page.mouse.up();
  await page.waitForFunction(() => document.querySelectorAll('#cards .card').length === 1);
  assert.deepStrictEqual(await page.evaluate(() => window.__calls.filter((c) => c.cmd === 'open_source').map((c) => c.args)), [{ card: 'p2', index: 0 }]);

  // 7) 멈춤에 답하는 사이 온 카드를 그 답의 낡은 목록이 지우지 않는다
  await page.evaluate((c) => { window.__late = c; }, card('late'));
  await page.evaluate(() => window.yeobaek.flush(performance.now()));
  await page.waitForTimeout(200);
  assert.deepStrictEqual(await page.$$eval('#cards .card', (e) => e.map((x) => x.dataset.id)), ['late', 'z1']);

  // 8) 펴 둔 예측까지 묶음째 접었다. 그 예측이 맞아 카드가 옮겨 가도, 보이지 않던 카드를 따라가지 않는다
  const many = ['c1', 'c2', 'c3', 'c4', 'c5', 'c6', 'c7', 'c8'];
  await come(many, [guess(9, ['r1'])]);
  await page.click('.prediction summary');
  await page.click('#predict-section .fold > summary'); // 다시 누르면 접힌다
  await unfold(page, 'library');
  await page.setViewportSize({ width: 1280, height: 420 }); // 카드는 보이지 않고 아래 묶음들만 보인다
  await page.$eval('#panel', (p) => { document.activeElement.blur(); p.scrollTop = p.scrollHeight; });
  await page.mouse.move(5, 5);
  const title = await top('#library summary');
  await come(['r1', ...many], []);
  await stays('#library summary', title, '접힌 채로 보던 자리');

  await browser.close();
  console.log('ALL OK');
})().catch((e) => { console.error(e); process.exit(1); });
