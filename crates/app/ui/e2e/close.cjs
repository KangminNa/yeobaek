// 닫기 시험: 앱이 창을 닫기 전에 close-requested를 보내면, 화면은 먼저 받았다고 답하고(close_ack),
// 쓴 것을 기록한 뒤 고친 글이면 묻지 않고 저장하고(save_doc) 닫는다(close_now).
// 목적 양식에 적던 것도 함께 저장한다(다른 글을 열 때도).
// 고치지 않았으면 저장하지 않고 닫는다. 저장하지 못하면 묻는다: 취소면 닫지 않고(close_cancel) 글이 그대로 남는다.
// Tauri 백엔드는 가짜다. 실행: ui에서 `npm run dev`를 띄운 뒤 `node e2e/close.cjs`.
const assert = require('assert');
const { start, unfold } = require('./lib/app.cjs');

(async () => {
  const { browser, page } = await start({ height: 800 });
  await page.addInitScript(() => {
    window.__saveFails = false;
    window.__whileSaving = null;
    const { opened } = window.__fake;
    const names = ['글 종류', '하고 싶은 말', '쓰게 된 계기'];
    const purpose = (kind, fields) => ({ kind, fields, version: 1, layouts: { paper: names, essay: names } });
    window.__close = () => window.__emit('close-requested', null);
    const status = { weight: 0, signals: 0, out_of_sync: false, now: null, cards: null };
    window.__fake.install(async (cmd, args) => {
      if (cmd === 'setup_view') throw '시험';
      if (cmd === 'open_doc') return opened(args, { text: '서론.', purpose: purpose('essay', []) });
      if (cmd === 'save_purpose') {
        if (window.__purposeFails) throw '권한이 없습니다';
        window.__whilePurpose?.();
        window.__whilePurpose = null;
        return { purpose: purpose(args.kind, args.fields), status };
      }
      if (cmd === 'save_doc') {
        if (window.__saveFails) throw '디스크가 가득 찼습니다';
        window.__whileSaving?.();
        window.__whileSaving = null;
        return status;
      }
      if (cmd === 'close_ack' || cmd === 'close_now' || cmd === 'close_cancel') return null;
      return status;
    });
  });

  await page.goto('/');
  await page.evaluate(() => window.yeobaek.openPath('/서재/글/첫 글/본문.txt'));
  const cmds = () => page.evaluate(() => window.__calls.map((c) => c.cmd).filter((c) => !c.startsWith('plugin:')));
  const reset = () => page.evaluate(() => (window.__calls = window.__calls.filter((c) => c.cmd === 'plugin:event|listen')));
  const after = async (cmd) => {
    await page.waitForFunction((cmd) => window.__calls.some((c) => c.cmd === cmd), cmd);
    return cmds();
  };

  // 1) 고치고 바로 닫는다(1초 모으기 전): 받았다 → 쓴 것 기록 → 저장 → 닫기
  await page.click('.cm-content');
  await page.keyboard.press('Control+End');
  await page.keyboard.type(' 닫기 직전 문장.');
  await reset();
  await page.evaluate(() => window.__close());
  const seq = await after('close_now');
  assert.deepStrictEqual(seq, ['close_ack', 'record_edits', 'save_doc', 'close_now'], seq.join(','));
  const saved = await page.evaluate(() => window.__calls.find((c) => c.cmd === 'save_doc').args.text);
  assert.strictEqual(saved, '서론. 닫기 직전 문장.');
  assert.strictEqual(await page.textContent('#saved'), '저장됨');

  // 2) 고치지 않았으면 저장 없이 닫는다
  await reset();
  await page.evaluate(() => window.__close());
  assert.deepStrictEqual(await after('close_now'), ['close_ack', 'close_now']);

  // 3) 저장하지 못하면 묻는다. 취소면 닫지 않고 글이 그대로 있다
  await page.keyboard.type(' 더.');
  await page.evaluate(() => (window.__saveFails = true));
  await reset();
  await page.evaluate(() => window.__close());
  const cancelled = await after('close_cancel');
  assert.ok(cancelled.includes('ask_unsaved'), cancelled.join(','));
  assert.ok(!cancelled.includes('close_now'), cancelled.join(','));
  assert.ok((await page.evaluate(() => window.yeobaek.view.state.doc.toString())).endsWith(' 더.'));
  assert.strictEqual(await page.textContent('#saved'), '저장 못 함');
  assert.match(await page.textContent('#notice'), /디스크가 가득/);

  // 4) 다시 닫으며 "확인"이면 저장하지 않고 닫는다
  await reset();
  await page.evaluate(() => (window.__answer = 'leave'));
  await page.evaluate(() => window.__close());
  const forced = await after('close_now');
  assert.deepStrictEqual(forced.filter((c) => c.startsWith('close')), ['close_ack', 'close_now']);

  // 5) 저장하는 사이에 더 친 글도 저장한 뒤에 닫는다
  await page.evaluate(() => {
    window.__saveFails = false;
    const { view } = window.yeobaek;
    window.__whileSaving = () => view.dispatch({ changes: { from: view.state.doc.length, insert: ' 늦게 친 글.' }, userEvent: 'input.type' });
  });
  await reset();
  await page.evaluate(() => window.__close());
  await after('close_now');
  const last = await page.evaluate(() => window.__calls.filter((c) => c.cmd === 'save_doc').at(-1).args.text);
  assert.ok(last.endsWith(' 늦게 친 글.'), last);

  // 6) 목적 양식에 적던 것: 저장을 누르지 않고 닫아도 저장한다. 저장하는 사이에 더 적은 것도 저장한다
  const field = (name) => `textarea[data-field="${name}"]`;
  const purposes = () => page.evaluate(() => window.__calls.filter((c) => c.cmd === 'save_purpose').map((c) => Object.fromEntries(c.args.fields)));
  await unfold(page, 'purpose-section');
  await page.click('#purpose-edit');
  await reset();
  await page.evaluate(() => window.__close());
  assert.deepStrictEqual(await after('close_now'), ['close_ack', 'close_now'], '열기만 한 양식은 저장하지 않는다');
  await page.fill(field('하고 싶은 말'), '그늘은 길을 바꾼다');
  await page.evaluate(() => {
    window.__whilePurpose = () => {
      const ta = document.querySelector('textarea[data-field="쓰게 된 계기"]');
      ta.value = '지난여름';
      ta.dispatchEvent(new Event('input'));
    };
  });
  await reset();
  await page.evaluate(() => window.__close());
  assert.deepStrictEqual(await after('close_now'), ['close_ack', 'save_purpose', 'save_purpose', 'close_now']);
  assert.strictEqual((await purposes())[1]['하고 싶은 말'], '그늘은 길을 바꾼다');
  assert.strictEqual((await purposes())[1]['쓰게 된 계기'], '지난여름');

  // 7) 양식이 열려 있는 동안 "고치기"는 숨는다. 다시 불려도 적던 것이 남는다. ⌘S로도 저장하고 양식은 열려 있다. 취소하면 버린다
  await page.fill(field('쓰게 된 계기'), '올여름');
  assert.strictEqual(await page.isVisible('#purpose-edit'), false);
  await page.$eval('#purpose-edit', (b) => b.click());
  assert.strictEqual(await page.inputValue(field('쓰게 된 계기')), '올여름');
  await reset();
  await page.press(field('쓰게 된 계기'), 'Control+s');
  await after('save_purpose');
  assert.strictEqual((await purposes())[0]['쓰게 된 계기'], '올여름');
  await page.fill(field('쓰게 된 계기'), '버릴 말');
  await page.click('.purpose-form >> text=취소');
  assert.match(await page.textContent('#purpose'), /올여름/);
  await reset();
  await page.evaluate(() => window.__close());
  await after('close_now');
  assert.deepStrictEqual(await purposes(), []);

  // 8) 목적을 저장하지 못하면 묻고, 그만두면 다른 글을 열지 않고 적던 것이 그대로 있다. 저장되면 연다
  await page.click('#purpose-edit');
  await page.fill(field('쓰게 된 계기'), '남아야 할 말');
  await page.evaluate(() => Object.assign(window, { __purposeFails: true, __answer: 'stay' }));
  await reset();
  await page.evaluate(() => window.yeobaek.openPath('/서재/글/둘째 글/본문.txt'));
  assert.ok((await cmds()).includes('ask_unsaved'));
  assert.ok(!(await cmds()).includes('open_doc'));
  assert.strictEqual(await page.inputValue(field('쓰게 된 계기')), '남아야 할 말');
  assert.match(await page.textContent('#notice'), /목적을 저장하지 못했습니다: 권한이 없습니다/);
  await page.evaluate(() => (window.__purposeFails = false));
  await reset();
  await page.evaluate(() => window.yeobaek.openPath('/서재/글/둘째 글/본문.txt'));
  const moved = await cmds();
  assert.ok(moved.indexOf('save_purpose') >= 0 && moved.indexOf('save_purpose') < moved.indexOf('open_doc'), moved.join(','));
  assert.strictEqual((await purposes())[0]['쓰게 된 계기'], '남아야 할 말');
  assert.strictEqual(await page.$('.purpose-form'), null, '새 글의 목적을 보인다');

  console.log('ALL OK');
  await browser.close();
})().catch((e) => {
  console.error(e);
  process.exit(1);
});
