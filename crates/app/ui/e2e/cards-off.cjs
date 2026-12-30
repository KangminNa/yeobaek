// 모은 카드를 치우면 "치운 자료"로 접히고 되돌릴 수 있다. 자판만으로도 된다. 새로 온 카드에는 "새것"이 붙고, 보이지 않는 곳에 오면 칸 위의 단추로 간다.
// Tauri 백엔드는 가짜다. 실행: ui에서 `npm run dev`를 띄운 뒤 `node e2e/cards-off.cjs [스크린샷 경로]`.
const assert = require('assert');
const { start, more } = require('./lib/app.cjs');

(async () => {
  const { browser, page } = await start({ height: 700, at: { drawer: true } });
  await page.addInitScript(() => {
    const { now, opened } = window.__fake;
    const card = (id, status = 'new') => ({
      id, kind: 'evidence', about: `자료 ${id} <b>`, summary: `${id}의 요약입니다. 두 줄쯤 되는 글이라 카드마다 높이가 있습니다.`,
      sources: [{ title: '논문', locator: `https://arxiv.org/abs/${id}`, quote: 'a quoted sentence' }],
      keywords: [], anchor_text: '', status, trigger_reason: '{}', created_at_ms: 1,
    });
    let cards = ['a1', 'a2', 'a3', 'a4', 'a5'].map((id) => card(id));
    const none = { open: [], hits: 0, missed: 0, recent: [] };
    window.__have = (id) => { cards = [card(id), ...cards]; };
    window.__come = (...ids) => {
      cards = [...ids.map((id) => card(id)), ...cards];
      window.__emit('collected', { added: ids.length, error: null });
    };
    window.__fake.install(async (cmd, args) => {
      if (cmd === 'list_cards') return structuredClone(cards);
      if (cmd === 'predictions_view') return none;
      if (cmd === 'set_card_off') {
        if (window.__broken) throw '기록하지 못했습니다';
        cards = cards.map((c) => (c.id === args.card ? card(c.id, args.off ? 'bad' : 'new') : c));
        return [structuredClone(cards), none];
      }
      if (cmd === 'open_doc') return opened(args, { text: '서론.', cards: structuredClone(cards) });
      return { weight: 0, signals: 0, out_of_sync: false, now: args.idle ? now : null, cards: null, review: null, predictions: null };
    });
  });
  await page.goto('/');
  await page.mouse.move(5, 5);
  await page.evaluate(() => window.yeobaek.openPath('/서재/글/첫 글/본문.txt'));
  await page.waitForSelector('#cards .card');
  const ids = (sel = '#cards .card') => page.$$eval(sel, (ls) => ls.map((l) => l.dataset.id));
  const fresh = () => page.$$eval('#cards .card', (ls) => ls.filter((l) => !l.querySelector('.fresh').hidden).map((l) => l.dataset.id));
  const of = (id, what) => `#panel [data-id="${id}"] ${what}`;
  const settle = () => page.waitForTimeout(150);

  // 1) 이미 있던 카드는 새것이 아니다
  assert.deepStrictEqual(await fresh(), []);
  assert.strictEqual(await page.isVisible('#cards-new'), false);
  assert.strictEqual(await page.isVisible('#cards-off'), false);

  // 2) 치우면 목록에서 빠지고 접어 둔 곳에 들어간다
  await more(page);
  await page.click(of('a2', '.card-dismiss'));
  await settle();
  assert.deepStrictEqual(await ids(), ['a1', 'a3', 'a4', 'a5']);
  assert.strictEqual(await page.textContent('#cards-off summary'), '치운 자료 1');
  assert.strictEqual(await page.isVisible('.card-off'), false, '접혀 있다');

  // 3) 자판만으로: 초점이 다음 카드의 같은 단추로 간다(접혀 있으면 펴는 자리로)
  await page.focus(of('a3', '.card-dismiss'));
  await page.keyboard.press('Enter');
  await settle();
  const focus = () => page.evaluate(() => [document.activeElement.className, document.activeElement.closest('li')?.dataset.id]);
  assert.deepStrictEqual(await focus(), ['link card-dismiss', 'a4']);
  await page.$eval(of('a5', '.more'), (d) => { d.open = false; });

  // 4) 길어서 위가 가려진 카드를 치우면 다음 카드가 처음부터 보인다
  await page.setViewportSize({ width: 1280, height: 260 });
  await page.$eval(of('a4', '.card-dismiss'), (b) => b.scrollIntoView({ block: 'start' }));
  await page.click(of('a4', '.card-dismiss'));
  await settle();
  const cut = await page.evaluate(() => document.querySelector('#cards [data-id="a5"]').getBoundingClientRect().top - document.querySelector('#panel').getBoundingClientRect().top);
  assert.ok(cut >= -1, `다음 카드의 위가 ${cut}만큼 가려졌다`);
  await page.setViewportSize({ width: 1280, height: 700 });

  // 5) 되돌리면 제자리로 온다. 새것이 아니다. 하나도 남지 않으면 접는 줄도 사라진다
  await page.click('#cards-off summary');
  assert.match(await page.textContent('.card-off'), /자료 a2 <b>/);
  if (process.argv[2]) await page.screenshot({ path: process.argv[2] });
  for (const id of ['a2', 'a3', 'a4']) {
    await page.click(of(id, '.card-back'));
    await settle();
  }
  assert.deepStrictEqual(await ids(), ['a1', 'a2', 'a3', 'a4', 'a5']);
  assert.deepStrictEqual(await fresh(), []);
  assert.strictEqual(await page.isVisible('#cards-off'), false);

  // 6) 못 치우면 그대로 두고 알린다
  await more(page);
  await page.evaluate(() => { window.__broken = true; });
  await page.click(of('a1', '.card-dismiss'));
  await settle();
  assert.match(await page.textContent('#notice'), /치우지 못했습니다/);
  assert.strictEqual((await ids()).length, 5);
  await page.evaluate(() => { window.__broken = false; });

  // 7) 읽는 중에 위에 새것이 오면 읽던 자리는 그대로고, 단추가 몇 개인지 말한다. 누르면 그리로 가고 단추는 사라진다
  await page.$eval(of('a3', '.card-dismiss'), (b) => b.closest('li').scrollIntoView());
  const top = () => page.$eval('#panel [data-id="a3"] p', (e) => e.getBoundingClientRect().top);
  const was = await top();
  await page.evaluate(() => window.__come('n2', 'n1'));
  await page.waitForSelector('#cards-new:visible');
  assert.strictEqual(await page.textContent('#cards-new'), '새 자료 2개 보기');
  assert.ok(Math.abs((await top()) - was) <= 1);
  assert.deepStrictEqual(await fresh(), ['n2', 'n1']);
  await page.click('#cards-new');
  await page.waitForSelector('#cards-new', { state: 'hidden' });
  assert.deepStrictEqual(await fresh(), ['n2', 'n1'], '본 뒤에도 무엇이 새것인지는 남는다');

  // 8) 다음 자료가 오면 본 것의 표시는 뗀다
  await page.evaluate(() => window.__come('m1'));
  await settle();
  assert.deepStrictEqual(await fresh(), ['m1']);

  // 9) 보지 않은 새것을 치우면 셈에서도 빠진다. 다른 글을 열면 처음부터다
  await page.$eval(of('a5', 'p'), (e) => e.scrollIntoView());
  await page.evaluate(() => window.__come('k1'));
  await page.waitForSelector('#cards-new:visible');
  await page.$eval(of('k1', '.card-dismiss'), (b) => b.click());
  await page.waitForSelector('#cards-new', { state: 'hidden' });
  await page.evaluate(() => { window.__have('둘째 글의 카드'); return window.yeobaek.openPath('/서재/글/둘째/본문.txt'); });
  await settle();
  assert.strictEqual((await ids())[0], '둘째 글의 카드');
  assert.deepStrictEqual(await fresh(), []);
  // 글을 열 때 이미 치워져 있던 카드를 되돌려도 새것이 아니다
  await page.click('#cards-off summary');
  await page.click(of('k1', '.card-back'));
  await settle();
  assert.ok((await ids()).includes('k1'));
  assert.deepStrictEqual(await fresh(), []);

  await browser.close();
  console.log('ALL OK');
})().catch((e) => { console.error(e); process.exit(1); });
