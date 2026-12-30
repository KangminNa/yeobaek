// 추천 글 시험: 누르면 AI가 쓴 추천 글과 근거를 가운데 칸에 보이고, 본문은 "본문에 넣기"를 누를 때만 바뀐다.
// 넣으면 이어 쓴 문단 바로 뒤에 들어가고 첫 빈칸이 골라진다. ⌘Z 한 번에 넣은 글만 빠진다. 그사이 쓴 글만큼 밀린 자리에도 맞게 넣는다.
// 저절로 온 추천은 쓰는 중에도, 보던 것이 남아 있을 때도 바꿔 끼우지 않는다. 실패하면 알리고 지난 추천을 둔다. 바깥 글은 HTML이 아니다.
// Tauri 백엔드는 가짜다. 실행: ui에서 `npm run dev`를 띄운 뒤 `node e2e/suggest.cjs [스크린샷 경로]`.
const assert = require('assert');
const { menu } = require('./lib/app.cjs');
const { openSuggest, TEXT, HERE, SHADE, CALL } = require('./lib/suggest.cjs');

(async () => {
  const { browser, page, calls, doc, picked, whats, status, of, open, expand } = await openSuggest({}, () => {
    window.__t.short = '목적을 적거나 100자 넘게 쓰면 추천할 수 있습니다.';
  });
  const undo = () => page.keyboard.press('Control+z');
  assert.deepStrictEqual(await calls('set_suggesting'), [{ on: false }], '켜기 전에는 저절로 추천하지 않는다');

  // 짧으면 까닭을 보이고 눌러도 부르지 않는다
  await page.waitForFunction(() => /100자 넘게/.test(document.querySelector('#suggest-status').textContent));
  assert.strictEqual(await page.getAttribute('#suggest-go', 'aria-disabled'), 'true');
  await page.click('#suggest-go', { force: true });
  assert.strictEqual((await calls('suggest_now')).length, 0);
  await page.evaluate(() => { window.__t.short = null; });
  await open();
  await page.waitForFunction(() => document.querySelector('#suggest-go').ariaDisabled === 'false');
  assert.match(await status(), /“본문에 넣기”를 누르세요/);

  // 누르면 추천 글과 근거. 기다리는 동안 또 눌러도 한 번만 부른다. 글을 막 열어 커서를 모르면 null
  await page.click('#suggest-go');
  await page.click('#suggest-go', { force: true });
  assert.match(await status(), /AI에 보냈습니다\. 계속 쓰셔도 됩니다/);
  await page.waitForSelector('#suggest .suggestion');
  assert.deepStrictEqual(await calls('suggest_now'), [{ cursor: null }]);
  assert.deepStrictEqual(await whats(), ['그늘과 기온 차이', '전화를 끊은 뒤', '평상의 이웃들']);
  assert.match(await status(), /^AI\(echo\)가 썼습니다/);
  assert.deepStrictEqual(await page.$$eval('#suggest > li > details', (l) => l.map((d) => d.open)), [true, false, false], '첫 추천만 펼친다');
  const shown = (await page.$$eval(of(0, '.suggest-text > *'), (l) => l.map((e) => e.textContent)));
  assert.deepStrictEqual(shown, [SHADE.split('\n\n')[0], SHADE.split('\n\n')[1]]);
  assert.strictEqual(await page.textContent(of(0, '.more .suggest-tail')), `넣을 자리: ${HERE}`);
  assert.deepStrictEqual(await page.$$eval(of(0, 'b'), (l) => l.map((b) => b.textContent)), ['[평상에 앉아 있던 사람]'], '채울 곳은 굵게');
  assert.match(await page.textContent(of(0, '.suggest-basis')), /지금 문단 그해.*모은 자료 가로수와 기온: <img src=x/);
  assert.strictEqual(await page.$('#suggest img'), null);
  assert.strictEqual(await page.evaluate(() => window.__xss), undefined);
  assert.strictEqual(await doc(), TEXT, '추천은 본문이 아니다');
  if (process.argv[2]) await page.screenshot({ path: process.argv[2] });

  // 앞을 고쳐 쓰자마자 넣어도 이어 쓴 문단 바로 뒤에 들어가고 첫 빈칸이 골라진다
  await page.click('.cm-content');
  await page.keyboard.press('Control+Home');
  await page.keyboard.type('지난봄 ');
  await page.click(of(0, '.suggest-insert'));
  const after = (text) => `지난봄 ${TEXT.replace(HERE, `${HERE}\n\n${text}`)}`;
  await page.waitForFunction((t) => window.yeobaek.view.state.doc.toString() === t, after(SHADE));
  assert.strictEqual(await picked(), '[평상에 앉아 있던 사람]');
  const put = (await calls('record_edits')).flatMap((c) => c.edits).find((e) => e.make);
  assert.deepStrictEqual([put.via, put.make, put.inserted.trim()], ['ai_write', 100, SHADE]);
  assert.match(await page.textContent('#notice'), /본문에 넣었습니다/);
  assert.strictEqual(await page.isVisible('#ask-ai'), false, '골라 둔 빈칸에는 AI 버튼을 띄우지 않는다(위 줄을 가린다)');

  // 바로 빈칸을 채운다. 되돌리기는 채운 말, 넣은 글, 그 앞의 글 차례로 하나씩
  await page.keyboard.type('할머니');
  assert.strictEqual(await doc(), after(SHADE.replace('[평상에 앉아 있던 사람]', '할머니')));
  await undo();
  assert.strictEqual(await doc(), after(SHADE));
  await page.waitForFunction(() => /본문에 넣음/.test(document.querySelector('#suggest').textContent), null, { timeout: 8000 });
  assert.strictEqual(await page.isVisible(of(0, '.suggest-insert')), false);
  assert.deepStrictEqual(await page.$$eval('#suggest > li > details', (l) => l.map((d) => d.open)), [false, false, false], '다음 것을 저절로 펼치지 않는다');
  await undo();
  assert.strictEqual(await doc(), `지난봄 ${TEXT}`);
  await page.waitForFunction(() => !/본문에 넣음/.test(document.querySelector('#suggest').textContent), null, { timeout: 8000 });
  assert.strictEqual(await page.isVisible(of(0, '.suggest-insert')), true, '되돌리면 전처럼 보인다');

  // 커서가 있는 문단 뒤에 넣기. 두 번 빨리 눌러도 한 번만
  await page.click('.cm-content');
  await page.keyboard.press('Control+Home');
  await expand(1);
  await page.evaluate((s) => { const b = document.querySelector(s); b.click(); b.click(); }, of(1, '[data-act="here"]'));
  await page.waitForFunction((c) => window.yeobaek.view.state.doc.toString().includes(c), CALL);
  await page.waitForFunction(() => /본문에 넣음/.test(document.querySelector('#suggest').textContent), null, { timeout: 1500 }); // 멈추기를 기다리지 않는다
  assert.strictEqual(await doc(), `지난봄 ${TEXT.replace('베였다.', `베였다.\n\n${CALL}`)}`);
  await undo();
  assert.strictEqual(await doc(), `지난봄 ${TEXT}`);

  // 근거: 내 문단은 본문의 그 자리, 모은 자료는 정보 칸의 그 카드(닫혀 있으면 연다)
  await expand(0);
  await page.click(of(0, '.suggest-basis button'));
  // 그 문단 끝에 커서만 둔다: 이어 친 글이 문단을 지우지 않는다
  await page.waitForFunction((t) => { const { doc, selection: { main } } = window.yeobaek.view.state; return main.empty && main.head === doc.toString().indexOf(t) + t.length; }, HERE);
  await menu(page, '#show-panel');
  assert.strictEqual(await page.isVisible('#panel'), false);
  await page.click(of(0, '.suggest-basis li:nth-child(2) button'));
  assert.ok(await page.isVisible('#panel .card.picked'));

  // 치우면 그 자리에 되돌리기만 남는다. 글을 더 쓰면 그것도 사라진다
  await expand(0);
  await page.click(of(0, '[data-act="off"]'));
  await page.waitForFunction((s) => document.querySelector(s).textContent === '치웠습니다: 그늘과 기온 차이 되돌리기', of(0));
  assert.strictEqual(await page.evaluate(() => document.activeElement.dataset.act), 'back');
  await page.click(of(0, '[data-act="back"]'));
  await page.waitForSelector(of(0, '.suggest-insert'));
  await page.click(of(0, '[data-act="off"]'));
  await page.waitForSelector(of(0, '[data-act="back"]'));
  const dismissed = (off) => ({ event: 7, index: 0, off });
  assert.deepStrictEqual(await calls('dismiss_suggestion'), [true, false, true].map(dismissed));
  await page.click('.cm-content');
  await page.keyboard.type('y');
  await page.waitForFunction(() => document.querySelectorAll('#suggest > .suggestion').length === 2, null, { timeout: 8000 });

  // 저절로 온 추천: 쓰는 중에는 그대로, 온 뒤에 더 쓰고 멈추면 그린다
  const arrive = (what) => page.evaluate((what) => window.__t.arrive(what), what);
  const drawn = (what) => page.waitForFunction((w) => document.querySelector('#suggest .suggest-what').textContent === w, what, { timeout: 8000 });
  await page.keyboard.type('y');
  await arrive('쓰는 사이 온 추천');
  await page.keyboard.type('y');
  await page.waitForTimeout(1500);
  assert.deepStrictEqual(await whats(), ['전화를 끊은 뒤', '평상의 이웃들']);
  await drawn('쓰는 사이 온 추천');

  // 멈춘 뒤에 온 것은 보던 것을 바꿔 끼우지 않는다. 누르면 그리고, 앞의 것은 지난 추천으로
  await arrive('보는 사이 온 추천');
  await page.waitForSelector('#suggest-new:not([hidden])');
  assert.match(await status(), /보던 것은 그대로 두었습니다/);
  assert.deepStrictEqual(await whats(), ['쓰는 사이 온 추천']);
  await page.click('#suggest-new');
  await drawn('보는 사이 온 추천');
  assert.strictEqual(await page.isVisible('#suggest-new'), false);
  assert.match(await status(), /^AI\(echo\)가 썼습니다/);
  assert.match(await page.textContent('#suggest-past .suggest-what'), /쓰는 사이 온 추천/);

  // 실패: 알리고 지난 추천을 둔다. 다시 누를 수 있다
  await page.evaluate(() => { window.__t.fail = '두뇌를 쓸 수 없습니다: 연결 실패'; });
  await page.click('#suggest-go');
  await page.waitForFunction(() => /추천받지 못했습니다: 두뇌를.*아래는 지난번 추천입니다/.test(document.querySelector('#suggest-status').textContent));
  assert.strictEqual(await page.getAttribute('#suggest-go', 'aria-disabled'), 'false');
  assert.deepStrictEqual(await whats(), ['보는 사이 온 추천']);

  // 다시 받으면 앞의 것은 지난 추천에. 거기서도 넣을 수 있다
  await page.evaluate(() => { window.__t.fail = ''; });
  await page.click('#suggest-go');
  await page.waitForFunction(() => document.querySelectorAll('#suggest > .suggestion').length === 3);
  await page.click('#suggest-past > summary');
  assert.match(await page.textContent('#suggest-past .suggestion'), /보는 사이 온 추천/);
  await page.click('#suggest-past .suggestion summary');
  await page.click('#suggest-past .suggest-insert');
  await page.waitForFunction(() => window.yeobaek.view.state.doc.toString().includes('새 추천 글이다.'));

  // 켜면 자동으로 하는 일이 쉬는 까닭을 그 칸 옆에. 켠 것도 끈 것도 앱을 다시 열 때 그대로다
  const reopened = async () => {
    await page.reload();
    await page.waitForFunction(() => window.__calls.some((c) => c.cmd === 'set_suggesting'));
    return calls('set_suggesting');
  };
  await page.evaluate(() => { window.__t.resting = '오늘 자동 추천에 쓸 양을 다 썼습니다.'; });
  await page.click('#auto-section summary');
  await page.check('#suggest-auto');
  await page.waitForFunction(() => /양을 다 썼습니다/.test(document.querySelector('#suggest-rest').textContent));
  await page.uncheck('#suggest-auto');
  await page.waitForFunction(() => document.querySelector('#suggest-rest').textContent === '');
  await page.check('#suggest-auto');
  assert.deepStrictEqual(await reopened(), [{ on: true }]);
  await page.uncheck('#suggest-auto');
  assert.deepStrictEqual(await reopened(), [{ on: false }]);
  await browser.close();
  console.log('ALL OK');
})().catch((e) => { console.error(e); process.exit(1); });
