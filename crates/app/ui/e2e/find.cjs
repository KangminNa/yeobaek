// 본문에서 찾기·바꾸기 시험: Mod-F로 열고, Enter로 옮겨 다니고, 바꾸고, 되돌린다.
// 바꾼 것은 `replace`로 기록되고 앱의 사본(받은 편집을 차례로 적용한 글)이 화면과 같다. 블록 자리 줄은 건드리지 않는다.
// 실행: ui에서 `npm run dev`를 띄운 뒤 `node e2e/find.cjs [스크린샷 경로]`.
const assert = require('assert');
const { start } = require('./lib/app.cjs');

const TEXT = '가로수가 선 길.\n\n[[블록 1]]\n\n' + '사이 문단이다.\n\n'.repeat(60) + '가로수를 심었다. 가로수는 자란다.';

(async () => {
  const { browser, page } = await start();
  await page.addInitScript((text) => {
    const { opened } = window.__fake;
    window.__fake.install(async (cmd, args) => {
      if (cmd === 'setup_view') throw '시험';
      if (cmd === 'open_doc') return opened(args, { text: args.path === '/가' ? text : '다른 글' });
      return { weight: 0, signals: 0, out_of_sync: false };
    });
  }, TEXT);
  await page.goto('http://localhost:1420');
  await page.waitForFunction(() => window.yeobaek);
  const key = (k) => page.keyboard.press(k);
  const doc = () => page.evaluate(() => window.yeobaek.view.state.doc.toString());
  const picked = () => page.evaluate(() => { const { state } = window.yeobaek.view; const r = state.selection.main; return [state.sliceDoc(r.from, r.to), r.from]; });
  const count = () => page.textContent('.find-count');
  const focused = () => page.evaluate(() => document.activeElement.getAttribute('aria-label') ?? document.activeElement.className);

  // 1) 글이 없으면 열리지 않는다
  await key('Control+f');
  assert.strictEqual(await page.$('.find'), null);
  await page.evaluate(() => window.yeobaek.openPath('/가'));
  await page.evaluate(() => { const { view } = window.yeobaek; view.focus(); view.dispatch({ selection: { anchor: 0 } }); });

  // 2) 열면 찾을 말에 초점. 적으면 몇 곳인지, Enter와 Shift+Enter로 옮겨 다닌다(끝에서 처음으로)
  await key('Control+f');
  assert.strictEqual(await focused(), '찾을 말');
  await page.keyboard.type('없는말');
  assert.strictEqual(await count(), '없음');
  assert.strictEqual(await page.isDisabled('.find >> text=모두 바꾸기'), true);
  await page.fill('.find [main-field]', '가로수');
  assert.strictEqual(await count(), '3곳');
  await key('Enter');
  assert.deepStrictEqual([await picked(), await count()], [['가로수', 0], '1/3']);
  await key('Enter');
  assert.deepStrictEqual([await picked(), await count()], [['가로수', TEXT.indexOf('가로수를')], '2/3']);
  assert.strictEqual(await focused(), '찾을 말', '초점은 찾는 칸에 남는다');
  // 찾은 곳이 화면 안에 있다(찾는 칸에 가리지 않는다)
  await page.waitForFunction(() => {
    const m = document.querySelector('.cm-searchMatch-selected')?.getBoundingClientRect();
    return m && m.top >= document.querySelector('.find').getBoundingClientRect().bottom && m.bottom <= innerHeight;
  });
  if (process.argv[2]) await page.screenshot({ path: process.argv[2] });
  await key('Shift+Enter');
  await key('Shift+Enter');
  assert.strictEqual(await count(), '3/3');

  // 3) 한 곳 바꾸기, 이 칸에서 되돌리기
  await key('Enter');
  await key('Tab'); await key('Tab'); await key('Tab'); await key('Tab');
  assert.strictEqual(await focused(), '바꿀 말');
  await page.keyboard.type('나무');
  await key('Enter');
  assert.ok((await doc()).startsWith('나무가 선 길.'));
  assert.strictEqual(await count(), '1/2', '바꾸면 다음 곳으로 간다');
  await key('Control+z');
  assert.strictEqual(await doc(), TEXT);

  // 4) 모두 바꾸기: 한 번에 되돌아온다
  await page.click('.find >> text=모두 바꾸기');
  assert.strictEqual(await doc(), TEXT.replaceAll('가로수', '나무'));
  assert.strictEqual(await count(), '3곳을 바꿨습니다');
  await key('Control+z');
  assert.strictEqual(await doc(), TEXT);

  // 5) 블록 자리 줄은 찾지 않는다
  await page.fill('.find [main-field]', '블록');
  assert.strictEqual(await count(), '없음');

  // 6) Esc로 닫으면 본문으로. 고른 글로 다시 열어도 블록을 건드리지 않고 바꿀 말이 남아 있다
  await key('Escape');
  assert.strictEqual(await page.$('.find'), null);
  assert.match(await focused(), /cm-content/);
  await page.evaluate(() => window.yeobaek.view.dispatch({ selection: { anchor: 0, head: 3 } }));
  await key('Control+f');
  assert.strictEqual(await page.inputValue('.find [main-field]'), '가로수');
  assert.strictEqual(await page.inputValue('.find input >> nth=1'), '나무');
  await page.click('.find >> text=모두 바꾸기');
  assert.strictEqual(await doc(), TEXT.replaceAll('가로수', '나무'));
  await key('Escape');

  // 7) 한글을 조합하던 중에 열어도 그 글자가 남고, 찾을 말도 한글로 조합해 적는다
  const cdp = await page.context().newCDPSession(page);
  const compose = (text) => cdp.send('Input.imeSetComposition', { text, selectionStart: text.length, selectionEnd: text.length });
  await key('Control+End');
  await compose('끝');
  await key('Control+f');
  await page.waitForTimeout(100);
  assert.ok((await doc()).endsWith('자란다.끝'));
  await page.fill('.find [main-field]', '');
  for (const t of ['ㄴ', '나']) await compose(t);
  await cdp.send('Input.insertText', { text: '나' });
  await compose('무');
  assert.strictEqual(await count(), '3곳');
  await cdp.send('Input.insertText', { text: '무' });
  assert.strictEqual(await page.inputValue('.find [main-field]'), '나무');
  // 옆 칸에 있어도 열린다
  await key('Escape');
  await page.focus('#question');
  await key('Control+f');
  assert.strictEqual(await focused(), '찾을 말');

  // 8) 기록: 바꾼 것은 replace이고, 받은 편집을 차례로 적용한 글이 화면과 같다
  await page.waitForTimeout(1500);
  const edits = await page.evaluate(() => window.__calls.filter((c) => c.cmd === 'record_edits').flatMap((c) => c.args.edits));
  let mirror = TEXT;
  for (const e of edits) {
    assert.strictEqual(mirror.slice(e.pos, e.pos + e.deleted.length), e.deleted);
    mirror = mirror.slice(0, e.pos) + e.inserted + mirror.slice(e.pos + e.deleted.length);
  }
  assert.strictEqual(mirror, await doc());
  assert.deepStrictEqual(edits.filter((e) => e.deleted === '가로수').map((e) => e.via), Array(7).fill('replace'));

  // 9) 다른 글을 열면 닫힌다
  await page.evaluate(() => window.yeobaek.openPath('/나'));
  await page.waitForFunction(() => !document.querySelector('.find'));

  await browser.close();
  console.log(process.exitCode ? '화면 오류' : 'ALL OK');
})().catch((e) => { console.error(e); process.exit(1); });
