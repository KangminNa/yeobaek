// 여백 시험: 왼쪽은 내 글, 오른쪽은 여백 하나(위에 추천 글, 아래에 자료와 정보). 메뉴와 글쇠로 따로 여닫고, 둘 다 닫으면 글이 가운데로 온다.
// 여백은 이어 쓸 문단과 같은 높이에서 시작한다. 쓰는 동안은 비어 있고, 멈추거나 마우스를 움직이면 다시 보인다. 저장하지 못한 것은 쓰는 동안에도 보인다.
// 다시 켜도 고른 그대로다. 어느 너비에서도 옆으로 넘치지 않는다. 물음 칸은 추천 글이 길어도 보인다. 덮는 화면이 열려 있으면 글쇠를 듣지 않는다.
// Tauri 백엔드는 가짜다. 실행: ui에서 `npm run dev`를 띄운 뒤 `node e2e/columns.cjs [스크린샷 경로]`.
const assert = require('assert');
const { menu } = require('./lib/app.cjs');
const { openSuggest } = require('./lib/suggest.cjs');

(async () => {
  const { browser, page, receive, open, calls } = await openSuggest({ width: 1440, height: 900 }, () => localStorage.setItem('yeobaek.suggest', '1'));
  const box = (s) => page.evaluate((s) => { const r = document.querySelector(s).getBoundingClientRect(); return [Math.round(r.left), Math.round(r.right)]; }, s);
  const seen = async () => [await page.isVisible('#suggest-panel'), await page.isVisible('#panel')];
  const pressed = () => page.$$eval('#show-suggest, #show-panel', (l) => l.map((b) => b.ariaPressed === 'true'));
  const focus = () => page.evaluate(() => document.activeElement.closest('#editor, #suggest-panel, #panel')?.id);
  /** 창 크기를 바꾸고, 화면이 넓이가 바뀐 것을 알 때까지 기다린다 */
  const size = async (width, height = 800) => {
    await page.setViewportSize({ width, height });
    await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
  };

  // 글과 여백 하나. 둘은 창 가운데에 모인다. 추천을 받아도 물음 칸이 보인다
  await receive();
  const text = () => page.evaluate(() => { const l = document.querySelector('.cm-content'), s = getComputedStyle(l), r = l.getBoundingClientRect(); return [r.left + parseFloat(s.paddingLeft), r.right - parseFloat(s.paddingRight)].map(Math.round); });
  const column = async () => [await text(), await box('#suggest-panel'), await box('#panel')];
  assert.deepStrictEqual(await column(), [[220, 876], [948, 1252], [948, 1252]]);
  assert.strictEqual((await box('#title'))[0] + 32, 220, '제목과 본문의 왼쪽이 같다');
  assert.ok(await page.isVisible('#question') && (await page.evaluate(() => document.querySelector('#question').getBoundingClientRect().bottom <= innerHeight)));
  assert.ok(await page.evaluate(() => document.fonts.check('16px Pretendard') && [...document.fonts].some((f) => f.family === 'Pretendard' && f.status === 'loaded')), '앱에 든 글꼴로 그린다');
  if (process.argv[2]) await page.screenshot({ path: process.argv[2] });

  // 추천은 이어질 문단과 같은 줄에서 시작한다. 글을 굴리면 따라간다
  const middle = (s, i = 0) => page.evaluate(([s, i]) => { const r = document.querySelectorAll(s)[i].getBoundingClientRect(); return r.top + r.height / 2; }, [s, i]);
  const level = async (what) => { await page.waitForTimeout(80); const [a, b] = [await middle('.cm-line', 2), await middle('#suggest summary')]; assert.ok(Math.abs(a - b) <= 2, `${what}: 글 ${a}, 여백 ${b}`); };
  await page.mouse.move(5, 5);
  await page.evaluate(() => window.yeobaek.view.focus());
  await level('처음');
  await page.evaluate(() => { window.yeobaek.view.scrollDOM.scrollTop = 60; });
  await level('굴린 뒤');
  await page.evaluate(() => { window.yeobaek.view.scrollDOM.scrollTop = 0; });

  // 쓰는 동안은 비어 있다. 자리는 그대로여서 글이 움직이지 않는다. 마우스를 움직이면 바로, 멈추면 저절로 보인다
  const blank = async () => [await page.isVisible('#side'), await page.isVisible('#menu-open'), await page.isVisible('#saved')];
  const typing = async () => { await page.keyboard.type('가'); await page.waitForTimeout(260); };
  await typing();
  assert.deepStrictEqual([await blank(), await text()], [[false, false, false], [220, 876]]);
  assert.strictEqual(await page.isVisible('#title'), true);
  await page.mouse.move(9, 9);
  assert.deepStrictEqual(await blank(), [true, true, true]);
  await typing();
  assert.strictEqual(await page.isVisible('#side'), false);
  await page.waitForSelector('#side', { timeout: 7000 });
  // 저장하지 못했으면 쓰는 동안에도 보인다
  await page.evaluate(() => { window.__t.full = true; });
  await page.keyboard.press('Control+s');
  await page.waitForFunction(() => document.querySelector('#saved').textContent === '저장 못 함');
  await typing();
  assert.deepStrictEqual(await blank(), [false, false, true]);
  await page.evaluate(() => { window.__t.full = false; });
  // "쓰는 동안에도 보기"를 켜면 비우지 않는다
  await page.mouse.move(5, 5);
  await menu(page, '#show-writing');
  await page.click('.cm-content');
  await typing();
  assert.deepStrictEqual(await blank(), [true, true, true]);
  await menu(page, '#show-writing');
  // 글쇠로 여백에 가면 보인다
  await page.click('.cm-content');
  await typing();
  await page.keyboard.press('Control+3');
  assert.deepStrictEqual([await page.isVisible('#side'), await focus()], [true, 'panel']);
  await page.keyboard.press('Escape');

  // 메뉴: Esc와 바깥을 누르면 닫힌다
  await page.click('#menu-open');
  assert.strictEqual(await page.evaluate(() => document.activeElement.id), 'new');
  await page.keyboard.press('Escape');
  assert.deepStrictEqual([await page.isVisible('#menu'), await focus()], [false, 'editor']);
  await page.click('#menu-open');
  await page.click('#title');
  assert.strictEqual(await page.isVisible('#menu'), false);

  // 하나를 끄면 다른 하나는 그 자리에 있다
  await menu(page, '#show-panel');
  assert.deepStrictEqual([await seen(), await pressed()], [[true, false], [true, false]]);
  assert.deepStrictEqual([await text(), await box('#suggest-panel')], [[220, 876], [948, 1252]]);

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

  // 저절로 추천을 켰어도(기본은 꺼짐) 추천 칸을 닫아 둔 동안에는 쉰다
  assert.deepStrictEqual((await calls('set_suggesting')).map((c) => c.on), [true, false]);

  // 물음 칸에서 조합 중 Esc는 조합을 그만두는 것이다
  await page.keyboard.press('Control+2');
  assert.deepStrictEqual((await calls('set_suggesting')).map((c) => c.on), [true, false, true]);
  await page.click('#question');
  await page.evaluate(() => document.activeElement.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', isComposing: true, bubbles: true, cancelable: true })));
  assert.strictEqual(await focus(), 'suggest-panel');

  // 덮는 화면이 열려 있으면 듣지 않는다
  await menu(page, '#show-panel');
  assert.deepStrictEqual(await seen(), [true, false]);
  await page.evaluate(() => { document.querySelector('main').inert = true; });
  await page.keyboard.press('Control+3');
  assert.deepStrictEqual(await seen(), [true, false]);
  await page.evaluate(() => { document.querySelector('main').inert = false; });

  // 다시 켜도 고른 그대로
  await page.reload();
  await open();
  assert.deepStrictEqual([await seen(), await pressed()], [[true, false], [true, false]]);

  // 둘 다 끄면 글이 가운데로 온다
  await menu(page, '#show-suggest');
  assert.deepStrictEqual([await seen(), await text()], [[false, false], [392, 1048]]);
  await menu(page, '#show-panel');
  await menu(page, '#show-suggest');
  assert.deepStrictEqual(await seen(), [true, true]);
  // 예전 판이 남긴 꼴도 읽는다
  await page.evaluate(() => localStorage.setItem('yeobaek.columns', '{"wide":["panel"],"narrow":null}'));
  await page.reload();
  await open();
  assert.deepStrictEqual(await seen(), [false, true]);
  await menu(page, '#show-suggest');

  // 어느 너비에서도 넘치지 않는다
  await receive();
  for (const [w, h] of [[720, 480], [800, 600], [1000, 700], [1079, 700], [1080, 700], [1280, 720], [1360, 800], [1470, 900], [1920, 1080]]) {
    await size(w, h);
    const wide = await page.evaluate(() =>
      ['.bar', '.layout', '#editor .cm-scroller', '#side', '#suggest-panel', '#panel'].filter((s) => {
        const e = document.querySelector(s);
        return e.offsetParent && e.scrollWidth > e.clientWidth;
      }).concat(document.documentElement.scrollWidth > innerWidth || document.documentElement.scrollHeight > innerHeight || document.body.scrollHeight > innerHeight ? ['창'] : []));
    assert.deepStrictEqual(wide, [], `${w}에서 넘친다`);
    assert.strictEqual(await page.evaluate(() => document.querySelector('.bar').getBoundingClientRect().top), 0, `${w}: 막대가 밀려났다`);
  }

  // 새 글 제목을 적는 칸은 가장 좁은 창에서도 다 보인다
  await size(720, 480);
  await page.click('#menu-open');
  await page.$eval('#new-form', (f) => { f.hidden = false; });
  assert.ok(await page.isVisible('#new-title'));
  const cut = await page.$$eval('.bar button, .bar input', (l) => l.filter((e) => e.offsetParent && e.getBoundingClientRect().right > innerWidth).map((e) => e.id || e.textContent));
  assert.deepStrictEqual(cut, []);
  await browser.close();
  console.log('ALL OK');
})().catch((e) => { console.error(e); process.exit(1); });
