// 추천 글 다시 쓰기 시험: "더 짧게", "다르게"를 누르거나 말로 적으면 그 추천의 글만 새로 쓰고, 앞의 글로 돌아갈 수 있다.
// 다시 쓰는 동안 지금 글은 그대로 보이고 넣을 수 있다. 본문을 쓰는 중에 온 답은 멈춘 뒤에 그린다. 실패하면 까닭을 보이고 적은 말을 남긴다.
// 넣는 것은 보고 있던 글이다. 한글 조합 중 Enter는 보내지 않는다. 다른 글을 열면 앞 글의 답은 그리지 않는다.
// Tauri 백엔드는 가짜다. 실행: ui에서 `npm run dev`를 띄운 뒤 `node e2e/rewrite.cjs [스크린샷 경로]`.
const assert = require('assert');
const { openSuggest, TEXT, HERE, SHADE } = require('./lib/suggest.cjs');

(async () => {
  const { browser, page, calls, doc, whats, of, open, receive, expand } = await openSuggest();
  const own = SHADE.split('\n\n')[0];
  const text = (n) => page.textContent(of(n, '.suggest-text p[id]'));
  const note = (n) => page.textContent(of(n, '.suggest-note'));
  const turns = (n) => page.textContent(of(n, '.suggest-turns'));
  const reads = (n, t) => page.waitForFunction(([s, t]) => document.querySelector(s)?.textContent === `AI${t}`, [of(n, '.suggest-text p[id]'), t]);
  const act = (n, name) => of(n, `[data-act="${name}"]`);
  await receive();

  // 누르면 그 추천만 다시 쓴다. 기다리는 동안 지금 글이 보이고, 또 눌러도 한 번만 부른다
  await page.click(act(0, 'short'));
  assert.match(await note(0), /다시 쓰는 중/);
  assert.strictEqual(await text(0), `AI${own}`);
  assert.strictEqual(await page.getAttribute(act(0, 'other'), 'aria-disabled'), 'true');
  await page.click(act(0, 'other'), { force: true });
  await reads(0, '다시 쓴 글이다(더 짧게).');
  assert.deepStrictEqual(await calls('rewrite_suggestion'), [{ event: 7, index: 0, version: 0, ask: '더 짧게', cursor: null }]);

  // 앞의 글로 돌아가 보고, 거기서 다르게
  assert.match(await turns(0), /앞의 글 2\/2 다음 글/);
  await page.click(act(0, 'older'));
  assert.strictEqual(await text(0), `AI${own}`);
  assert.match(await turns(0), /1\/2/);
  await page.click(act(0, 'other'));
  await reads(0, '다시 쓴 글이다(다르게).');
  assert.deepStrictEqual((await calls('rewrite_suggestion'))[1], { event: 7, index: 0, version: 0, ask: '', cursor: null });
  if (process.argv[2]) await page.screenshot({ path: process.argv[2] });

  // 말로 고치기: 조합 중 Enter와 Shift+Enter는 보내지 않는다. 보내면 칸을 비우고 초점은 남는다
  await page.click(act(0, 'ask'));
  await page.keyboard.type('할머니 이야기로');
  await page.evaluate((s) => document.querySelector(s).dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', isComposing: true, bubbles: true, cancelable: true })), act(0, 'ask'));
  await page.keyboard.press('Shift+Enter');
  assert.strictEqual((await calls('rewrite_suggestion')).length, 2);
  await page.keyboard.press('Enter');
  await reads(0, '다시 쓴 글이다(할머니 이야기로).');
  assert.strictEqual(await page.inputValue(act(0, 'ask')), '');
  assert.strictEqual(await page.evaluate(() => document.activeElement.dataset.act), 'ask');
  assert.match(await turns(0), /4\/4/);

  // 실패: 까닭을 보이고 지금 글과 적은 말을 둔다
  await page.evaluate(() => { window.__t.fail = '답이 늦어 멈췄습니다'; });
  await page.keyboard.type('더 담담하게');
  await page.keyboard.press('Enter');
  await page.waitForFunction((s) => /다시 쓰지 못했습니다: 답이 늦어/.test(document.querySelector(s).textContent), of(0, '.suggest-note'));
  assert.strictEqual(await text(0), 'AI다시 쓴 글이다(할머니 이야기로).');
  assert.strictEqual(await page.inputValue(act(0, 'ask')), '더 담담하게');
  await page.evaluate(() => { window.__t.fail = ''; });

  // 글 없이 온 추천은 "글로 써 보기"
  await expand(2);
  assert.strictEqual(await page.$(of(2, '.suggest-text')), null);
  await page.click(act(2, 'write'));
  await reads(2, '다시 쓴 글이다(다르게).');
  assert.strictEqual(await page.$(of(2, '.suggest-turns')), null, '볼 수 있는 글은 하나다');

  // 본문을 쓰는 중에 온 답은 멈춘 뒤에 그린다
  await page.click(act(2, 'short'));
  await page.click('.cm-content');
  await page.keyboard.press('Control+End');
  await page.keyboard.type(' 이어 쓴다.');
  await page.waitForTimeout(1500);
  assert.match(await note(2), /다시 쓰는 중/);
  assert.strictEqual((await calls('rewrite_suggestion')).at(-1).version, 1, '빈 글을 빼고 세지 않는다');
  await reads(2, '다시 쓴 글이다(더 짧게).');

  // 넣는 것은 보고 있던 글이다
  await page.click(act(0, 'older'));
  await page.click(act(0, 'older'));
  await page.click(act(0, 'older'));
  assert.strictEqual(await text(0), `AI${own}`);
  await page.click(act(0, 'insert'));
  await page.waitForFunction((t) => window.yeobaek.view.state.doc.toString() === t, `${TEXT.replace(HERE, `${HERE}\n\n${SHADE}`)} 이어 쓴다.`);
  assert.strictEqual((await calls('record_edits')).flatMap((c) => c.edits).find((e) => e.make)?.make ?? 100, 100);

  // 다른 글을 열면 앞 글의 답은 그리지 않는다
  page.on('dialog', (d) => d.accept()); // 저장하지 않은 내용
  await page.evaluate(() => { window.__t.ms = 1200; });
  await expand(1);
  await page.click(act(1, 'other'));
  await page.evaluate(() => { window.__t.items = window.__t.items.map((s) => ({ ...s, event: 20 })); });
  await page.evaluate(() => { window.__t.doc = ''; });
  await open('/서재/글/둘째 글/본문.txt');
  await page.waitForSelector('#suggest .suggestion');
  await page.waitForTimeout(1600);
  assert.strictEqual((await whats()).length, 3);
  assert.strictEqual(await page.$('#suggest .suggest-note:has-text("다시 쓰는 중")'), null);
  assert.strictEqual(await doc(), TEXT);
  await browser.close();
  console.log('ALL OK');
})().catch((e) => { console.error(e); process.exit(1); });
