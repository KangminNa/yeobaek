// AI 쓰기 칸이 글을 상하게 하지 않는지 본다.
// 긴 글 끝에서 열어도 칸과 "넣기"가 창 안에 있고, 쓰던 줄이 보인다. 미리보기가 길면 그 안에서 굴린다.
// 기다리는 동안 "그만"(적은 말은 남는다)과 Esc(칸에서도, 본문에서도)로 멈추고, 늦게 온 답은 버린다. 바로 다시 보낼 수 있다.
// 기다리다 본문에 이어 쓰면 칸은 한 줄로 접혀 쓰는 줄을 가리지 않는다. 답이 와도 접힌 채이고 "보기"로 펼친다.
// 문단을 줄바꿈까지 골라 고쳐도 다음 문단이 붙지 않는다. 고치는 칸은 웹에서 찾기를 끈 채로 열고 쓰는 칸의 기억을 바꾸지 않는다.
// 그림만 붙이거나 놓으면 본문은 그대로이고 까닭을 알린다. 글이 함께 있으면 글을 붙인다.
// Tauri 백엔드는 가짜다. 실행: ui에서 `npm run dev`를 띄운 뒤 `node e2e/write-stay.cjs [스크린샷 경로]`.
const assert = require('assert');
const { start } = require('./lib/app.cjs');

const DOC = Array.from({ length: 30 }, (_, i) => `${i + 1}번째 문단이다. 나무 그늘은 한낮의 길을 식힌다.`).join('\n\n');

(async () => {
  const { browser, page } = await start();
  await page.addInitScript((doc) => {
    window.__release = [];
    let made = 0;
    const { opened } = window.__fake;
    localStorage.removeItem('yeobaek.research');
    window.__fake.install(async (cmd, args) => {
      if (cmd === 'open_doc') return opened(args, { text: doc });
      if (cmd === 'write_context')
        return ['목적', '쓰는 곳 문단 4', '고정한 결정 3', '모은 것 12'].map((label, i) => ({ key: `k${i}`, label, fixed: false }));
      if (cmd === 'make') {
        const n = ++made;
        await new Promise((r) => window.__release.push(r));
        const long = args.instruction === '길게' ? '\n길게 쓴 줄이다.'.repeat(80) : '';
        return { id: 100 + n, text: `답 ${n}${long}`, error: null, model: 'mock/echo', sources: [], dropped: 0 };
      }
      if (cmd === 'list_cards') return [];
      return { weight: 0, signals: 0, out_of_sync: false, now: null, cards: null };
    });
  }, DOC);
  await page.setViewportSize({ width: 1440, height: 800 });
  await page.goto('/');
  await page.evaluate(() => window.yeobaek.openPath('/서재/글/첫 글/본문.txt'));
  const makes = () => page.evaluate(() => window.__calls.filter((c) => c.cmd === 'make').map((c) => c.args));
  const doc = () => page.evaluate(() => window.yeobaek.view.state.doc.toString());
  const release = async () => {
    await page.waitForFunction(() => window.__release.length > 0);
    await page.evaluate(() => window.__release.shift()());
    await page.waitForTimeout(150);
  };
  const waiting = async (n) => {
    await page.waitForFunction((n) => window.__calls.filter((c) => c.cmd === 'make').length === n, n);
  };
  const inside = async (what) => {
    const [b, line] = await page.evaluate(() => {
      const v = window.yeobaek.view;
      const r = document.querySelector('#write').getBoundingClientRect();
      const c = v.coordsAtPos(v.state.selection.main.head);
      return [[r.top, r.bottom], c && [c.top, c.bottom]];
    });
    assert.ok(b[0] >= 8 && b[1] <= 792, `${what}: 칸이 창 안에 있다 ${b}`);
    assert.ok(line && line[1] <= b[0], `${what}: 쓰던 줄이 칸에 가리지 않는다 ${line} ${b}`);
  };

  // 1) 긴 글의 끝에서 연다
  await page.click('.cm-content');
  await page.keyboard.press('Control+End');
  await page.keyboard.press('Enter');
  await page.keyboard.press('Enter');
  await page.keyboard.press('Space');
  await page.waitForTimeout(200);
  await inside('열 때');
  const before = await doc();

  // 2) 그만: 칸과 적은 말이 남고, 늦게 온 답은 버린다. 앞의 것이 끝나지 않아도 다시 보낸다
  await page.keyboard.type('잘못 보낸 말', { delay: 5 });
  await page.keyboard.press('Enter');
  await waiting(1);
  assert.strictEqual(await page.evaluate(() => document.activeElement === document.querySelector('#write textarea')), true, '초점이 남는다');
  assert.deepStrictEqual(await page.$$eval('.write-actions button:not([hidden])', (b) => b.map((x) => x.textContent)), ['그만']);
  await page.keyboard.type('더');
  await page.click('.write-actions >> text=그만');
  assert.strictEqual(await page.inputValue('#write textarea'), '잘못 보낸 말', '적은 말은 남고, 기다리는 동안은 고쳐지지 않는다');
  assert.strictEqual(await page.isVisible('.write-preview'), false);
  await page.fill('#write textarea', '길게');
  await page.keyboard.press('Enter');
  await waiting(2);
  await release();
  assert.strictEqual(await page.textContent('.write-preview'), '자료를 찾아 쓰는 중…', '그만둔 부탁의 답은 버린다');

  // 3) 긴 미리보기: 칸도 "넣기"도 창 안에 있다
  await release();
  assert.match(await page.textContent('.write-preview'), /^답 2\n/);
  const btn = await page.locator('.write-actions >> text=넣기').boundingBox();
  assert.ok(btn.y > 0 && btn.y + btn.height < 800, `넣기가 창 안에 있다 ${btn.y}`);
  const box = await page.locator('#write').boundingBox();
  assert.ok(box.y >= 8 && box.y + box.height <= 792.5, `${box.y} ${box.height}`);
  if (process.argv[2]) await page.screenshot({ path: process.argv[2] });

  // 4) 이어 고치다 그만두면 앞 미리보기가 그대로 있다. 기다리는 동안 Esc는 칸을 닫는다(칸에서도, 본문에서도)
  await page.keyboard.type('더 짧게');
  await page.keyboard.press('Enter');
  await waiting(3);
  await page.click('.write-actions >> text=그만');
  assert.match(await page.textContent('.write-preview'), /^답 2\n/);
  await page.keyboard.press('Enter');
  await waiting(4);
  await page.keyboard.press('Escape');
  assert.strictEqual(await page.isVisible('#write'), false, '칸에서 Esc');
  await page.keyboard.press('Control+j');
  await page.keyboard.type('또');
  await page.keyboard.press('Enter');
  await waiting(5);
  await page.evaluate(() => window.yeobaek.view.focus());
  await page.keyboard.press('Escape');
  assert.strictEqual(await page.isVisible('#write'), false, '본문에서 Esc');
  for (let i = 0; i < 3; i++) await release();
  assert.strictEqual(await page.isVisible('#write'), false, '늦게 온 답이 칸을 다시 열지 않는다');
  assert.strictEqual(await doc(), before);

  // 화면 맨 아랫줄에서 열면, 칸이 그 줄을 가리지 않게 본문이 굴러 올라간다
  await page.evaluate(() => {
    const v = window.yeobaek.view;
    v.scrollDOM.scrollTop = 300;
    v.dispatch({ selection: { anchor: v.posAtCoords({ x: 400, y: 780 }, false) } });
    v.focus();
  });
  await page.waitForTimeout(100);
  await page.keyboard.press('Control+j');
  await page.waitForTimeout(150);
  await inside('맨 아랫줄');
  await page.keyboard.type('기다린다');
  await page.keyboard.press('Enter');
  await waiting(6);
  await inside('기다리는 동안');
  await page.keyboard.press('Escape');
  await release();

  // 4-2) 기다리는 동안 그 자리에서 이어 쓴다: 칸이 한 줄로 접히고, 몇 문단을 써도 치는 줄이 보인다
  const base = await doc();
  const bare = async (what) => {
    const [b, line, focus] = await page.evaluate(() => {
      const v = window.yeobaek.view;
      const r = document.querySelector('#write').getBoundingClientRect();
      const c = v.coordsAtPos(v.state.selection.main.head);
      return [[r.top, r.bottom], c && [c.top, c.bottom], v.hasFocus];
    });
    assert.ok(focus, `${what}: 초점은 본문에`);
    assert.ok(b[1] - b[0] < 50 && b[1] <= 800, `${what}: 한 줄이다 ${b}`);
    assert.ok(line && line[0] >= 0 && line[1] <= b[0], `${what}: 치는 줄이 보인다 ${line} ${b}`);
  };
  const seen = () => page.$$eval('.write-actions button', (b) => b.filter((x) => x.offsetParent).map((x) => x.textContent));
  await page.click('.cm-content');
  await page.keyboard.press('Control+End');
  await page.keyboard.press('Enter');
  await page.keyboard.press('Enter');
  await page.keyboard.press('Space');
  await page.keyboard.type('이어쓰기');
  await page.keyboard.press('Enter');
  await waiting(7);
  await page.evaluate(() => window.yeobaek.view.focus());
  const mine = Array.from({ length: 12 }, (_, i) => `기다리며 쓴 ${i + 1}번째 문단이다. ` + '나무 그늘은 한낮의 길을 식힌다. '.repeat(3).trim());
  for (const [i, p] of mine.entries()) {
    if (i) {
      await page.keyboard.press('Enter');
      await page.keyboard.press('Enter');
    }
    await page.keyboard.type(p);
    await page.waitForTimeout(30);
    await bare(`${i + 1}번째 문단`);
  }
  assert.deepStrictEqual(await seen(), ['그만']);
  if (process.argv[2]) await page.screenshot({ path: process.argv[2].replace(/(\.png)?$/, '-fold.png') });
  // 빈 줄의 Space는 그냥 공백이다(새 칸을 열어 기다리던 답을 잃지 않는다)
  await page.keyboard.press('Enter');
  await page.keyboard.press('Space');
  await page.keyboard.press('Backspace');
  await page.keyboard.press('Backspace');
  await release();
  await bare('답이 온 뒤');
  assert.deepStrictEqual(await seen(), ['보기', '버리기']);
  assert.strictEqual(await page.textContent('.write-preview'), '써 달라고 한 글이 왔습니다');
  await page.keyboard.type('.');
  await bare('답이 온 뒤에 이어 쓴다');
  await page.keyboard.press('Backspace');
  const grown = `${base}\n\n${mine.join('\n\n')}`;
  assert.strictEqual(await doc(), grown);
  // 보기: 멀리 있어도 넣을 자리로 와서 펼친다. Mod-J도 같다. 이어 쓴 글과 다른 문단으로 들어간다
  await page.keyboard.press('Control+j');
  await page.waitForTimeout(150);
  assert.deepStrictEqual(await seen(), ['넣기', '다시', '버리기']);
  assert.strictEqual(await page.textContent('.write-preview'), '답 7');
  const [at, wbox] = await page.evaluate((n) => {
    const r = document.querySelector('#write').getBoundingClientRect();
    return [window.yeobaek.view.coordsAtPos(n), [r.top, r.bottom]];
  }, base.length + 2);
  assert.ok(at && at.top >= 0 && at.bottom <= wbox[0] && wbox[1] <= 792.5, `넣을 자리 바로 아래 ${JSON.stringify(at)} ${wbox}`);
  assert.strictEqual(await page.evaluate(() => document.activeElement === document.querySelector('#write textarea')), true);
  await page.click('.write-actions >> text=넣기');
  assert.strictEqual(await doc(), `${base}\n\n답 7\n\n${mine.join('\n\n')}`);
  // 접은 채 그만: 적은 말이 있는 칸으로 돌아온다
  await page.keyboard.press('Control+j');
  await page.keyboard.type('멈출 말');
  await page.keyboard.press('Enter');
  await waiting(8);
  await page.evaluate(() => window.yeobaek.view.focus());
  await page.click('.write-actions >> text=그만');
  await page.waitForTimeout(100);
  assert.strictEqual(await page.inputValue('#write textarea'), '멈출 말');
  assert.strictEqual(await page.isVisible('#write .quick'), true);
  await page.keyboard.press('Escape');
  await release();
  await page.evaluate((base) => {
    const v = window.yeobaek.view;
    v.dispatch({ changes: { from: 0, to: v.state.doc.length, insert: base } });
  }, base);

  // 5) 문단을 세 번 눌러(줄바꿈까지) 고친다. 웹에서 찾기는 꺼져 있고, 켜도 쓰는 칸의 기억은 그대로다
  await page.evaluate(() => {
    const v = window.yeobaek.view;
    v.dispatch({ selection: { anchor: 0 }, scrollIntoView: true });
  });
  await page.waitForTimeout(100);
  await page.click('.cm-line >> nth=0', { clickCount: 3 });
  const picked = await page.evaluate(() => {
    const r = window.yeobaek.view.state.selection.main;
    return window.yeobaek.view.state.sliceDoc(r.from, r.to);
  });
  assert.ok(picked.endsWith('\n'), '세 번 누르면 줄바꿈까지 골라진다');
  await page.keyboard.press('Control+j');
  assert.strictEqual(await page.getAttribute('#write .web', 'aria-pressed'), 'false', '고치는 칸은 찾지 않는다');
  await page.click('#write .web');
  assert.strictEqual(await page.evaluate(() => localStorage.getItem('yeobaek.research')), null);
  await page.click('#write .web');
  await page.click('#write .quick >> text=맞춤법');
  await release();
  const last = (await makes()).at(-1);
  assert.deepStrictEqual([last.selection, last.research], [[0, picked.length - 1], false]);
  await page.click('.write-actions >> text=넣기');
  assert.strictEqual(await doc(), before.replace(picked, '답 9\n'), '다음 문단이 붙지 않는다');

  // 6) 그림만 붙이면 고른 글도 그대로이고 알린다. 글이 함께 있으면 글을 붙인다. 그림을 놓아도 같다
  const now = await doc();
  const give = (type, text) =>
    page.evaluate(
      ([type, text]) => {
        const v = window.yeobaek.view;
        v.focus();
        v.dispatch({ selection: { anchor: 0, head: 3 } });
        const data = new DataTransfer();
        if (text !== null) data.items.add(new File([new Uint8Array([137, 80, 78, 71])], 'a.png', { type: 'image/png' }));
        if (text) data.setData('text/plain', text);
        const init = { bubbles: true, cancelable: true };
        const e =
          type === 'paste'
            ? new ClipboardEvent('paste', { ...init, clipboardData: data })
            : new DragEvent('drop', { ...init, dataTransfer: data, clientX: 400, clientY: 200 });
        v.contentDOM.dispatchEvent(e);
        const said = document.querySelector('#notice').textContent;
        document.querySelector('#notice').textContent = '';
        return [said, e.defaultPrevented];
      },
      [type, text],
    );
  // null: 그림을 붙여도 WebKit은 빈 클립보드처럼 알린다
  for (const [how, text] of [['paste', ''], ['paste', null], ['drop', '']]) {
    const [said, stopped] = await give(how, text);
    assert.match(said, /그림은 아직 본문에 넣지 못합니다/, how);
    assert.strictEqual(stopped, true);
    assert.strictEqual(await doc(), now, how);
  }
  assert.strictEqual((await give('paste', '글도 있다'))[0], '');
  assert.strictEqual(await doc(), '글도 있다' + now.slice(3));

  await browser.close();
  console.log('ALL OK');
})().catch((e) => { console.error(e); process.exit(1); });
