// 카드의 "출처 달기": 커서가 있는 문장에 번호가, 글 끝에 목록이 한 번에 들어가고 한 번에 되돌려진다. 자리는 앱이 정한다(가짜).
// 커서를 둔 적 없거나, 답을 기다리는 사이 본문이 바뀌었거나, 앱이 거절하면 본문은 그대로다.
// 실행: ui에서 `npm run dev`를 띄운 뒤 `node e2e/cite.cjs [스크린샷 경로]`.
const assert = require('assert');
const { start, more } = require('./lib/app.cjs');

(async () => {
  const { browser, page } = await start({ height: 700, at: { drawer: true } });
  await page.addInitScript(() => {
    const { now, opened } = window.__fake;
    const src = (n) => ({ title: `자료 ${n} <b>`, locator: `https://a.kr/${n}`, quote: '구절' });
    const card = (id, sources) => ({
      id, kind: 'evidence', about: '숲', summary: '요약입니다.', sources, keywords: [], anchor_text: '', status: 'new', trigger_reason: '{}', created_at_ms: 1,
    });
    const cards = [card('a', [src(1), src(2)]), card('f', [{ title: '책', locator: '/서재/책.pdf', quote: '구절' }])];
    window.__fake.install(async (cmd, args) => {
      if (cmd === 'list_cards') return cards;
      if (cmd === 'open_doc') return opened(args, { text: '숲은 시원하다.\n\n길은 덥다.', cards });
      if (cmd === 'cite') {
        await window.__wait;
        if (window.__no) throw window.__no;
        return window.__cited;
      }
      return { weight: 0, signals: 0, out_of_sync: false, now: args.idle ? now : null, cards: null, review: null, predictions: null };
    });
  });
  await page.goto('/');
  await page.evaluate(() => window.yeobaek.openPath('/서재/글/첫 글/본문.txt'));
  await page.waitForSelector('#cards .card');
  const doc = () => page.evaluate(() => [...document.querySelectorAll('.cm-line')].map((l) => l.textContent).join('\n'));
  const calls = (cmd) => page.evaluate((cmd) => window.__calls.filter((c) => c.cmd === cmd).map((c) => c.args), cmd);
  const said = () => page.textContent('#notice');
  const press = (i) => page.locator('#cards [data-id="a"] .source-cite').nth(i).click();
  const FIRST = '숲은 시원하다.\n\n길은 덥다.';
  assert.strictEqual(await page.$('#cards [data-id="f"] .source-cite'), null, '이 컴퓨터의 파일은 달지 않는다');

  await more(page);

  // 1) 커서를 둔 적 없으면 묻지도 않는다
  await press(0);
  assert.match(await said(), /커서를 두고/);
  assert.deepStrictEqual(await calls('cite'), []);

  // 2) 친 글을 먼저 보내고, 커서와 몇 번째 출처인지로 묻는다. 번호와 목록이 함께 들어간다
  await page.click('.cm-line');
  await page.keyboard.press('Control+Home');
  await page.keyboard.press('End');
  await page.keyboard.type(' 참');
  const TYPED = FIRST.replace('다.\n', '다. 참\n');
  await page.evaluate(() => (window.__cited = { n: 1, listed: true, puts: [{ at: 10, text: '[1]' }, { at: 18, text: '\n\n[1] 자료 2 <b>, https://a.kr/2' }] }));
  await press(1);
  await page.waitForFunction(() => document.querySelector('.cm-content').textContent.includes('[1]'));
  assert.deepStrictEqual(await calls('cite'), [{ card: 'a', index: 1, cursor: 10, path: '/서재/글/첫 글/본문.txt' }]);
  const order = await page.evaluate(() => window.__calls.map((c) => c.cmd).filter((c) => c === 'record_edits' || c === 'cite'));
  assert.ok(order.indexOf('record_edits') < order.indexOf('cite'), '친 글을 먼저 보낸다');
  assert.strictEqual(await doc(), TYPED.replace('참', '참[1]') + '\n\n[1] 자료 2 <b>, https://a.kr/2');
  assert.match(await said(), /\[1\] 번호를 달고 출처 목록에 적었습니다/);
  if (process.argv[2]) await page.screenshot({ path: process.argv[2] });

  // 3) 커서는 번호 뒤에 있어 바로 이어 쓴다. 되돌리면 이어 쓴 것, 단 것이 따로 빠진다
  await page.keyboard.type('말');
  assert.match(await doc(), /참\[1\]말/);
  await page.keyboard.press('Control+z');
  await page.keyboard.press('Control+z');
  assert.strictEqual(await doc(), TYPED);

  // 4) 앱은 사람이 친 글이 아니라고 듣는다
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === 'record_edits' && c.args.edits.some((e) => e.via === 'cite')));
  const edits = (await calls('record_edits')).flatMap((a) => a.edits);
  assert.strictEqual(edits.filter((e) => e.via === 'cite').length, 2);
  assert.ok(edits.filter((e) => e.via === 'type').every((e) => !e.inserted.includes('[')));

  // 5) 기다리는 사이 본문이 바뀌면 넣지 않는다
  await page.evaluate(() => { window.__wait = new Promise((r) => (window.__go = r)); });
  await press(0);
  await page.waitForFunction(() => window.__calls.filter((c) => c.cmd === 'cite').length === 2);
  await page.click('.cm-line');
  await page.keyboard.type('X');
  const now = await doc();
  await page.evaluate(() => window.__go());
  await page.waitForTimeout(100);
  assert.strictEqual(await doc(), now);
  assert.match(await said(), /본문이 바뀌어/);

  // 6) 앱이 거절하면 까닭을 보인다
  await page.evaluate(() => (window.__no = '이 문장에는 이미 달려 있습니다'));
  await press(0);
  await page.waitForTimeout(100);
  assert.match(await said(), /달지 못했습니다: 이 문장에는/);
  assert.strictEqual(await doc(), now);

  await browser.close();
  console.log('ok');
})().catch((e) => {
  console.error(e);
  process.exit(1);
});
