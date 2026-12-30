// 화면 구성 시험: 왼쪽 반은 내 글, 오른쪽 반은 옆 칸. 옆 칸은 위에 탭 하나(같이 쓰기, 대화, 이 글), 아래에 자료 한 줄이다.
// 쓰는 동안에도 비우지 않고, 그사이 온 자료는 숫자만 바뀐다. 접으면 글이 가운데로 온다. 다시 켜도 고른 그대로다.
// 글 목록에서 다른 글을 연다. 어느 너비에서도 옆으로 넘치지 않는다. 덮는 화면이 열려 있으면 글쇠를 듣지 않는다.
// Tauri 백엔드는 가짜다. 실행: ui에서 `npm run dev`를 띄운 뒤 `node e2e/columns.cjs [스크린샷 경로]`.
const assert = require('assert');
const { side } = require('./lib/app.cjs');
const { openSuggest } = require('./lib/suggest.cjs');

(async () => {
  const { browser, page, receive, open, calls } = await openSuggest({ width: 1440, height: 900 }, () => localStorage.setItem('yeobaek.suggest', '1'));
  const box = (s) => page.evaluate((s) => { const r = document.querySelector(s).getBoundingClientRect(); return [Math.round(r.left), Math.round(r.right)]; }, s);
  const PLACES = ['along', 'talk', 'info', 'panel'];
  const seen = async () => { const out = []; for (const p of PLACES) if (await page.isVisible(`#${p}`)) out.push(p); return out; };
  const focus = () => page.evaluate(() => document.activeElement.closest('#editor, .page')?.id);
  /** 창 크기를 바꾸고, 화면이 넓이가 바뀐 것을 알 때까지 기다린다 */
  const size = async (width, height = 800) => {
    await page.setViewportSize({ width, height });
    await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
  };
  const text = () => page.evaluate(() => { const l = document.querySelector('.cm-content'), s = getComputedStyle(l), r = l.getBoundingClientRect(); return [r.left + parseFloat(s.paddingLeft), r.right - parseFloat(s.paddingRight)].map(Math.round); });

  // 반반이다. 처음에는 같이 쓰기 탭이고 자료는 한 줄이다. 제목과 본문의 왼쪽이 같다
  await receive();
  assert.deepStrictEqual([await box('#editor'), await box('#side')], [[0, 720], [720, 1440]]);
  assert.deepStrictEqual([await seen(), await page.isVisible('#show-panel')], [['along'], true]);
  assert.strictEqual((await box('#title'))[0] + 32, (await text())[0]);
  assert.match(await page.textContent('#show-panel'), /^자료 \d/);
  assert.ok(await page.evaluate(() => document.fonts.check('16px Pretendard') && [...document.fonts].some((f) => f.family === 'Pretendard' && f.status === 'loaded')), '앱에 든 글꼴로 그린다');
  if (process.argv[2]) await page.screenshot({ path: process.argv[2] });

  // 쓰는 동안에도 그대로 보이고 글이 움직이지 않는다. 그사이 온 자료는 숫자만 바뀐다
  const was = await text();
  await page.click('.cm-content');
  await page.keyboard.type('가');
  const count = await page.textContent('#strip-count');
  await page.evaluate(() => window.__emit('collected', { added: 2, dropped: [], error: null, path: '/서재/글/첫 글/본문.txt', hold: null }));
  await page.waitForFunction(() => /새 자료 2/.test(document.querySelector('#strip-count').textContent));
  assert.strictEqual(await page.textContent('#strip-count'), `${count} · 새 자료 2`);
  await page.keyboard.type('나');
  for (const s of ['#suggest', '#show-panel', '#menu-open', '#docs-open', '#saved']) assert.ok(await page.isVisible(s), `쓰는 동안에도 보인다: ${s}`);
  assert.deepStrictEqual(await text(), was);

  // 자료를 펴도 위의 글은 남는다
  await page.click('#show-panel');
  assert.deepStrictEqual(await seen(), ['along', 'panel']);
  assert.ok(await page.isVisible('#suggest summary'));
  const heights = await page.$$eval('#along, #panel', (l) => l.map((e) => e.clientHeight));
  assert.ok(Math.abs(heights[0] - heights[1]) < 4, `반씩: ${heights}`);
  if (process.argv[3]) await page.screenshot({ path: process.argv[3] });

  // 탭: 누르거나 화살표로 바꾼다. 물음 칸은 아래에 있다
  await side(page, 'talk');
  assert.deepStrictEqual(await seen(), ['talk', 'panel']);
  await page.keyboard.press('ArrowRight');
  assert.deepStrictEqual([await seen(), await page.evaluate(() => document.activeElement.id)], [['info', 'panel'], 'tab-info']);
  assert.ok(await page.isVisible('#purpose') && (await page.isVisible('#now')), '목적과 현황은 처음부터 펴 있다');
  await page.click('#show-panel');
  await side(page, 'talk');
  const ask = await page.$eval('#ask', (e) => e.getBoundingClientRect().bottom);
  assert.ok(Math.abs(ask - (await page.$eval('#show-panel', (e) => e.getBoundingClientRect().top))) < 3, '물음 칸은 자료 줄 바로 위');

  // 글쇠: 그 칸으로 가고, 거기서 또 누르면 본문으로. Esc도 본문으로
  await page.click('.cm-content');
  await page.keyboard.press('Control+2');
  assert.strictEqual(await page.evaluate(() => document.activeElement.dataset.act), 'insert', '추천이 있으면 바로 넣기 단추로');
  await page.keyboard.press('Control+2');
  assert.deepStrictEqual([await seen(), await focus()], [['along'], 'editor']);
  await page.keyboard.press('Control+3');
  assert.deepStrictEqual([await seen(), await focus()], [['along', 'panel'], 'panel']);
  await page.keyboard.press('Control+3');
  assert.deepStrictEqual([await seen(), await focus()], [['along'], 'editor']);
  await page.keyboard.press('Control+4');
  assert.strictEqual(await page.evaluate(() => document.activeElement.id), 'question');
  await page.evaluate(() => document.activeElement.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', isComposing: true, bubbles: true, cancelable: true })));
  assert.strictEqual(await focus(), 'talk', '조합 중 Esc는 조합을 그만두는 것이다');
  await page.keyboard.press('Escape');
  assert.strictEqual(await focus(), 'editor');
  await page.keyboard.press('Control+5');
  assert.deepStrictEqual([await seen(), await focus()], [['info'], 'info']);
  await page.keyboard.press('Control+1');
  assert.strictEqual(await focus(), 'editor');

  // 저절로 추천을 켰어도(기본은 꺼짐) 추천이 안 보이는 동안에는 쉰다
  await side(page, 'along');
  const auto = (await calls('set_suggesting')).map((c) => c.on);
  assert.ok(auto.length >= 3 && auto.every((on, i) => on === (i % 2 === 0)) && auto.at(-1), String(auto));

  // 덮는 화면이 열려 있으면 듣지 않는다
  await page.evaluate(() => { document.querySelector('main').inert = true; });
  await page.keyboard.press('Control+3');
  assert.deepStrictEqual(await seen(), ['along']);
  await page.evaluate(() => { document.querySelector('main').inert = false; });

  // 접으면 글이 가운데로 온다. 다시 켜도 고른 그대로
  await page.click('#show-side');
  assert.deepStrictEqual([await seen(), await text(), await page.textContent('#show-side')], [[], [392, 1048], '옆 칸 펴기']);
  assert.strictEqual((await calls('set_suggesting')).at(-1).on, false);
  await page.reload();
  await open();
  assert.deepStrictEqual(await seen(), []);
  await page.keyboard.press('Control+3');
  assert.deepStrictEqual(await seen(), ['along', 'panel'], '글쇠로 가면 펴진다');
  await side(page, 'info');
  await page.reload();
  await open();
  assert.deepStrictEqual(await seen(), ['info', 'panel']);

  // 글 목록: 지금 글은 굵고, 다른 글을 누르면 연다. Esc와 바깥을 누르면 닫힌다
  await page.evaluate(() => {
    const invoke = window.__TAURI_INTERNALS__.invoke;
    window.__TAURI_INTERNALS__.invoke = async (cmd, args) => {
      const out = await invoke(cmd, args);
      return cmd === 'list_docs' ? [{ path: '/서재/글/첫 글/본문.txt', title: '첫 글', at: Date.now() }, { path: '/서재/글/<b>둘째</b>/본문.txt', title: '<b>둘째</b>', at: 1 }] : out;
    };
  });
  await page.click('#docs-open');
  await page.waitForSelector('#docs-list button');
  assert.deepStrictEqual(await page.$$eval('.doc-title', (l) => l.map((e) => [e.textContent, !!e.closest('[aria-current]')])), [['첫 글', true], ['<b>둘째</b>', false]]);
  if (process.argv[4]) await page.screenshot({ path: process.argv[4] });
  await page.keyboard.press('Escape');
  assert.deepStrictEqual([await page.isVisible('#docs'), await focus()], [false, 'editor']);
  await page.click('#docs-open');
  await page.click('#title');
  assert.strictEqual(await page.isVisible('#docs'), false);
  await page.click('#docs-open');
  await page.click('#docs-list li:nth-child(2) button');
  await page.waitForFunction(() => document.querySelector('#title').title.includes('둘째'));
  assert.strictEqual(await page.isVisible('#docs'), false);
  await page.click('#menu-open');
  assert.ok(await page.isVisible('#settings'));
  await page.keyboard.press('Escape');

  // 어느 너비에서도 넘치지 않는다
  await side(page, 'along');
  await receive();
  for (const [w, h] of [[720, 480], [800, 600], [1000, 700], [1280, 720], [1470, 900], [1920, 1080]]) {
    await size(w, h);
    for (const at of ['talk', 'info', 'along']) {
      await side(page, at);
      const wide = await page.evaluate(() =>
        ['.bar', '.layout', '#editor .cm-scroller', '#side', '.tabs', '#along', '#talk', '#info', '#panel', '#show-panel'].filter((s) => {
          const e = document.querySelector(s);
          return e.offsetParent && e.scrollWidth > e.clientWidth;
        }).concat(document.documentElement.scrollWidth > innerWidth || document.documentElement.scrollHeight > innerHeight || document.body.scrollHeight > innerHeight ? ['창'] : []));
      assert.deepStrictEqual(wide, [], `${w} ${at}에서 넘친다`);
    }
    assert.strictEqual(await page.evaluate(() => document.querySelector('.bar').getBoundingClientRect().top), 0, `${w}: 막대가 밀려났다`);
  }

  // 새 글 제목을 적는 칸은 가장 좁은 창에서도 다 보인다
  await size(720, 480);
  await page.click('#docs-open');
  await page.$eval('#new-form', (f) => { f.hidden = false; });
  assert.ok(await page.isVisible('#new-title'));
  const cut = await page.$$eval('.bar button, .bar input', (l) => l.filter((e) => e.offsetParent && e.getBoundingClientRect().right > innerWidth).map((e) => e.id || e.textContent));
  assert.deepStrictEqual(cut, []);
  await browser.close();
  console.log('ALL OK');
})().catch((e) => { console.error(e); process.exit(1); });
