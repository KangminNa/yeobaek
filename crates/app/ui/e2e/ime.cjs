// 한글 IME 시험: 화면을 실제 Chromium에 띄우고(Tauri 백엔드는 가짜), 조합 중 입력이 기록되지 않는지 본다.
// 실행: ui에서 `npm run dev`를 띄운 뒤 `node e2e/ime.cjs [스크린샷 경로]`. playwright와 chromium이 필요하다.
const assert = require('assert');
const { start } = require('./lib/app.cjs');

const INITIAL = '주장 하나.';

(async () => {
  const { browser, page } = await start({ height: 720 });
  await page.addInitScript((initial) => {
    const { opened } = window.__fake;
    window.__fake.install(async (cmd, args) => {
      if (cmd === 'open_doc') return opened(args, { text: initial });
      if (cmd === 'plugin:dialog|open') return '/서재/글/첫 글/본문.txt';
      return { weight: 0, signals: 0, out_of_sync: false };
    });
  }, INITIAL);
  await page.goto('http://localhost:1420');
  await page.evaluate(() => window.yeobaek.openPath('/서재/글/첫 글/본문.txt'));
  await page.click('.cm-content');
  await page.keyboard.press('Control+End');

  const cdp = await page.context().newCDPSession(page);
  const compose = (text) => cdp.send('Input.imeSetComposition', { text, selectionStart: text.length, selectionEnd: text.length });
  const commit = (text) => cdp.send('Input.insertText', { text });

  // 1) 한글 조합: ㅎ → 하 → 한 → 하(자모 지우기) → 할 → 확정
  await page.keyboard.type(' ');
  for (const t of ['ㅎ', '하', '한', '하', '할']) await compose(t);
  await commit('할');
  // 2) 다음 음절: ㅁ → 마 → 말 → 확정
  for (const t of ['ㅁ', '마', '말']) await compose(t);
  await commit('말');
  await page.waitForTimeout(1500);

  const edits = () => page.evaluate(() => window.__calls.filter((c) => c.cmd === 'record_edits').flatMap((c) => c.args.edits));
  let got = await edits();
  console.log('IME edits:', JSON.stringify(got.map((e) => [e.via, e.deleted, e.inserted])));
  const inserted = got.map((e) => e.inserted).join('');
  assert.ok(!/[ㄱ-ㅎㅏ-ㅣ]/.test(inserted), '조합 중 자모가 기록되면 안 된다');
  assert.ok(!got.some((e) => e.inserted === '하' || e.inserted === '한'), '조합 중간 글자가 기록되면 안 된다');
  // 조합 두 개가 바로 이어지면 CodeMirror가 첫 조합을 반영하기 전에 둘째가 시작되어 '할말' 하나로 올 수 있다.
  // 어느 쪽이든 확정된 음절만, 순서대로 기록되면 된다
  const typed = got.filter((e) => e.via === 'type').map((e) => e.inserted);
  assert.strictEqual(typed.join(''), ' 할말');
  assert.ok(typed.every((t) => [' ', '할', '말', '할말'].includes(t)), JSON.stringify(typed));

  // 3) 영어 타이핑, 지우기, 문단 끝(Enter 두 번)
  await page.keyboard.type('ok');
  await page.keyboard.press('Backspace');
  await page.keyboard.press('Enter');
  await page.keyboard.press('Enter');
  // 4) 붙여넣기
  await page.evaluate(() => {
    const dt = new DataTransfer();
    dt.setData('text/plain', '붙여넣은 글');
    document.querySelector('.cm-content').dispatchEvent(new ClipboardEvent('paste', { clipboardData: dt, bubbles: true, cancelable: true }));
  });
  // 5) 되돌리기
  await page.keyboard.press('Control+z');
  await page.waitForTimeout(1500);

  got = await edits();
  console.log('vias:', JSON.stringify(got.map((e) => e.via)));
  assert.ok(got.some((e) => e.via === 'delete' && e.deleted === 'k'));
  assert.ok(got.some((e) => e.via === 'paste' && e.inserted === '붙여넣은 글'));
  assert.ok(got.some((e) => e.via === 'undo'));

  // 6) 받은 편집만으로 처음 본문을 따라가면 편집기 본문과 같아야 한다(앱의 사본이 어긋나지 않음)
  const doc = await page.evaluate(() => window.yeobaek.view.state.doc.toString());
  let mirror = INITIAL;
  for (const e of got) {
    assert.strictEqual(mirror.slice(e.pos, e.pos + e.deleted.length), e.deleted, `어긋남 at ${e.pos}`);
    mirror = mirror.slice(0, e.pos) + e.inserted + mirror.slice(e.pos + e.deleted.length);
  }
  assert.strictEqual(mirror, doc);
  console.log('doc:', JSON.stringify(doc));

  // 7) 저장은 본문 전체를 보낸다
  await page.keyboard.press('Control+s');
  await page.waitForTimeout(300);
  const save = await page.evaluate(() => window.__calls.find((c) => c.cmd === 'save_doc'));
  assert.strictEqual(save.args.text, doc);
  assert.strictEqual(await page.textContent('#saved'), '저장됨');

  // 8) 조합이 끝나자마자 들어온 AI 글은 따로 적힌다. 한 편집으로 뭉치면 AI가 쓴 글이 사람이 친 글이 된다
  await page.evaluate(async () => {
    const { aiMake } = await import('/src/input.ts');
    const { view } = window.yeobaek;
    const put = () => view.dispatch({ changes: { from: view.state.doc.length, insert: ' AI 글.' }, userEvent: 'input.ai', annotations: aiMake.of(5) });
    view.contentDOM.addEventListener('compositionend', put, { once: true });
  });
  for (const t of ['ㄲ', '끄', '끝']) await compose(t);
  await commit('끝');
  await page.waitForTimeout(1500);
  got = (await edits()).slice(got.length);
  assert.deepStrictEqual(got.map((e) => [e.via, e.inserted, e.make]), [['type', '끝', undefined], ['ai_write', ' AI 글.', 5]]);

  if (process.argv[2]) await page.screenshot({ path: process.argv[2] });
  await browser.close();
  console.log('ALL OK');
})().catch((e) => { console.error(e); process.exit(1); });
