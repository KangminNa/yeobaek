// 세 칸 시험: 왼쪽부터 내 글, 추천 글, 정보. 옆 칸은 단추와 글쇠로 여닫고, 닫으면 그 자리를 본문이 쓴다. 다시 켜도 그대로다.
// 좁은 창에서는 옆 칸이 한 번에 하나다. 넓게 고른 것과 좁게 고른 것은 서로 바꾸지 않는다. 어느 너비에서도 옆으로 넘치지 않는다.
// 물음 칸은 추천 글이 길어도 늘 보인다. 덮는 화면이 열려 있으면 글쇠를 듣지 않는다.
// Tauri 백엔드는 가짜다. 실행: ui에서 `npm run dev`를 띄운 뒤 `node e2e/columns.cjs [스크린샷 경로]`.
const assert = require('assert');
const { openSuggest } = require('./lib/suggest.cjs');

(async () => {
  const { browser, page, receive, open, calls } = await openSuggest({ width: 1440, height: 900 });
  const box = (s) => page.evaluate((s) => { const r = document.querySelector(s).getBoundingClientRect(); return [Math.round(r.left), Math.round(r.right)]; }, s);
  const seen = async () => [await page.isVisible('#suggest-panel'), await page.isVisible('#panel')];
  const pressed = () => page.$$eval('.bar .column', (l) => l.map((b) => b.ariaPressed === 'true'));
  const focus = () => page.evaluate(() => document.activeElement.closest('#editor, #suggest-panel, #panel')?.id);
  /** 창 크기를 바꾸고, 화면이 넓이가 바뀐 것을 알 때까지 기다린다 */
  const size = async (width, height = 800) => {
    await page.setViewportSize({ width, height });
    await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
  };

  // 넓으면 셋. 추천을 받아도 물음 칸이 보인다
  await receive();
  assert.deepStrictEqual([await box('#editor'), await box('#suggest-panel'), await box('#panel')], [[0, 760], [760, 1140], [1140, 1440]]);
  assert.ok(await page.isVisible('#question') && (await page.evaluate(() => document.querySelector('#question').getBoundingClientRect().bottom <= innerHeight)));
  if (process.argv[2]) await page.screenshot({ path: process.argv[2] });

  // 단추로 닫으면 본문이 그 자리를 쓴다
  await page.click('#show-panel');
  assert.deepStrictEqual([await seen(), await pressed()], [[true, false], [true, false]]);
  assert.deepStrictEqual([await box('#editor'), await box('#suggest-panel')], [[0, 1060], [1060, 1440]]);

  // 글쇠: 그 칸으로 가고(닫혀 있으면 연다), 거기서 또 누르면 닫고 본문으로. Esc도 본문으로
  await page.click('.cm-content');
  await page.keyboard.press('Control+3');
  assert.deepStrictEqual([await seen(), await focus()], [[true, true], 'panel']);
  await page.keyboard.press('Control+2');
  assert.strictEqual(await page.evaluate(() => document.activeElement.dataset.act), 'insert', '추천이 있으면 바로 넣기 단추로');
  await page.keyboard.press('Escape');
  assert.strictEqual(await focus(), 'editor');
  await page.keyboard.press('Control+2');
  await page.keyboard.press('Control+2');
  assert.deepStrictEqual([await seen(), await focus()], [[false, true], 'editor']);
  await page.focus('#panel');
  await page.keyboard.press('Control+1');
  assert.strictEqual(await focus(), 'editor');

  // 추천 칸을 닫아 둔 동안에는 저절로 추천도 쉰다
  assert.deepStrictEqual((await calls('set_suggesting')).map((c) => c.on), [true, false]);

  // 물음 칸에서 조합 중 Esc는 조합을 그만두는 것이다
  await page.keyboard.press('Control+2');
  assert.deepStrictEqual((await calls('set_suggesting')).map((c) => c.on), [true, false, true]);
  await page.click('#question');
  await page.evaluate(() => document.activeElement.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', isComposing: true, bubbles: true, cancelable: true })));
  assert.strictEqual(await focus(), 'suggest-panel');

  // 덮는 화면이 열려 있으면 듣지 않는다
  await page.click('#show-panel');
  assert.deepStrictEqual(await seen(), [true, false]);
  await page.evaluate(() => { document.querySelector('main').inert = true; });
  await page.keyboard.press('Control+3');
  assert.deepStrictEqual(await seen(), [true, false]);
  await page.evaluate(() => { document.querySelector('main').inert = false; });

  // 다시 켜도 고른 그대로
  await page.reload();
  await open();
  assert.deepStrictEqual([await seen(), await pressed()], [[true, false], [true, false]]);
  await page.click('#show-panel');

  // 좁으면 하나씩. 다시 넓히면 넓을 때 고른 대로
  await size(1000);
  assert.deepStrictEqual(await seen(), [true, false]);
  await page.click('#show-panel');
  assert.deepStrictEqual([await seen(), await pressed()], [[false, true], [false, true]]);
  assert.deepStrictEqual([await box('#editor'), await box('#panel')], [[0, 660], [660, 1000]]);
  await page.click('#show-panel');
  assert.deepStrictEqual([await seen(), await box('#editor')], [[false, false], [0, 1000]]);
  await size(1200);
  assert.deepStrictEqual(await seen(), [true, true]);
  await size(1000);
  assert.deepStrictEqual(await seen(), [false, false]);
  await page.keyboard.press('Control+2');
  assert.deepStrictEqual(await seen(), [true, false]);

  // 어느 너비에서도 넘치지 않는다
  await receive();
  for (const [w, h] of [[720, 480], [800, 600], [1000, 700], [1079, 700], [1080, 700], [1280, 720], [1360, 800], [1470, 900], [1920, 1080]]) {
    await size(w, h);
    const wide = await page.evaluate(() =>
      ['.bar', '.layout', '#editor .cm-scroller', '#suggest-panel', '#suggest-scroll', '#panel'].filter((s) => {
        const e = document.querySelector(s);
        return e.offsetParent && e.scrollWidth > e.clientWidth;
      }).concat(document.documentElement.scrollWidth > innerWidth ? ['창'] : []));
    assert.deepStrictEqual(wide, [], `${w}에서 넘친다`);
  }

  // 새 글 제목을 적는 칸은 가장 좁은 창에서도 다 보인다
  await size(720, 480);
  await page.click('#new');
  const cut = await page.$$eval('.bar button, .bar input', (l) => l.filter((e) => e.offsetParent && e.getBoundingClientRect().right > innerWidth).map((e) => e.id || e.textContent));
  assert.deepStrictEqual(cut, []);
  await browser.close();
  console.log('ALL OK');
})().catch((e) => { console.error(e); process.exit(1); });
