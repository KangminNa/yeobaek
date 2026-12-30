// "모은 것" 시험: 자동 수집이 끝났다는 알림이 쓰는 중에 오면 패널을 건드리지 않고 다음 멈춤에 그린다.
// 멈춰 있을 때 오면 그때 그린다. 카드 글은 HTML로 해석되지 않고, 주소는 링크가 아니라 단추다(누르면 앱에 카드와 몇 번째인지만 보낸다. 복사도 된다). 실패 알림은 한 번만 보인다.
// Tauri 백엔드는 가짜다. 실행: ui에서 `npm run dev`를 띄운 뒤 `node e2e/cards.cjs [스크린샷 경로]`.
const assert = require('assert');
const { start, more } = require('./lib/app.cjs');

const CARD = {
  id: 'c1',
  kind: 'evidence',
  about: '가운데 정보',
  summary: '긴 문맥에서 가운데 정보가 덜 쓰인다는 자료입니다. <img src=x onerror="window.__xss=1">',
  sources: [{ title: 'Lost in the Middle', locator: 'https://arxiv.org/abs/2307.03172', quote: 'performance is often highest when relevant information occurs at the beginning or end' }],
  keywords: ['문맥'],
  anchor_text: '',
  status: 'new',
  trigger_reason: '{}',
  created_at_ms: 1,
};

(async () => {
  const { browser, page } = await start({ height: 800, at: { drawer: true } });
  await page.addInitScript((card) => {
    window.__cards = [];
    const { now, opened } = window.__fake;
    window.__fake.install(async (cmd, args) => {
      if (cmd === 'list_cards') return window.__cards;
      if (cmd === 'open_source' && window.__noBrowser) throw '브라우저를 열지 못했습니다. 주소를 복사해서 열어 주세요';
      if (cmd === 'predictions_view') return { open: [], hits: 0, missed: 0, recent: [] };
      if (cmd === 'open_doc') return opened(args, { text: '서론.' });
      if (cmd === 'record_edits')
        return { weight: 1, signals: 0, out_of_sync: false, now: args.idle ? now : null, cards: args.idle ? window.__cards : null };
      return { weight: 0, signals: 0, out_of_sync: false, now: null, cards: null };
    });
    window.__card = card;
  }, CARD);

  await page.goto('/');
  await page.evaluate(() => window.yeobaek.openPath('/서재/글/첫 글/본문.txt'));
  assert.match(await page.textContent('#cards'), /출처를 확인한 것만/);
  const calls = (cmd) => page.evaluate((cmd) => window.__calls.filter((c) => c.cmd === cmd).length, cmd);

  // 1) 쓰는 중에 수집이 끝나면: 패널을 건드리지 않는다
  await page.evaluate(() => {
    window.__mutations = 0;
    new MutationObserver((m) => (window.__mutations += m.length)).observe(document.getElementById('panel'), {
      subtree: true, childList: true, characterData: true, attributes: true,
    });
  });
  await page.click('.cm-content');
  await page.keyboard.press('Control+End');
  await page.keyboard.type(' 모델은 위치 인코딩을', { delay: 60 });
  await page.evaluate(() => {
    window.__cards = [window.__card];
    window.__emit('collected', { added: 1, error: null });
  });
  await page.keyboard.type(' 쓴다.', { delay: 60 });
  await page.waitForTimeout(300);
  assert.strictEqual(await page.evaluate(() => window.__mutations), 0, '쓰는 중 패널이 바뀌었다');
  assert.strictEqual(await calls('list_cards'), 0, '쓰는 중에는 카드를 읽지 않는다');

  // 2) 멈추면 그린다(record_edits가 카드를 함께 돌려준다)
  await page.waitForTimeout(5200);
  const text = await page.textContent('#cards');
  assert.match(text, /근거/);
  assert.match(text, /가운데 정보/);
  assert.match(text, /performance is often highest/);
  assert.match(text, /arxiv\.org\/abs\/2307\.03172/);
  assert.strictEqual(await page.$('#cards a'), null, '주소는 링크가 아니다');
  assert.strictEqual(await page.$('#cards img'), null, '카드 글은 HTML이 아니다');
  assert.strictEqual(await page.evaluate(() => window.__xss), undefined);

  // 2-1) 주소를 누르면 브라우저로 열어 달라고 한다. 화면은 그대로다. 못 열면 까닭을 알린다. 복사하면 주소가 담긴다
  const url = page.url();
  assert.strictEqual(await page.isVisible('#cards .source-open'), false, '출처와 단추는 접혀 있다');
  await page.click('#cards .more > summary');
  await page.click('#cards .source-open');
  assert.deepStrictEqual(await page.evaluate(() => window.__calls.filter((c) => c.cmd === 'open_source').map((c) => c.args)), [{ card: 'c1', index: 0 }]);
  assert.strictEqual(page.url(), url);
  await page.evaluate(() => {
    window.__noBrowser = true;
  });
  await page.click('#cards .source-open');
  await page.waitForTimeout(100);
  assert.match(await page.textContent('#notice'), /브라우저를 열지 못했습니다/);
  await page.context().grantPermissions(['clipboard-read']);
  await page.click('#cards .source-copy');
  assert.match(await page.textContent('#notice'), /주소를 복사했습니다/);
  assert.strictEqual(await page.evaluate(() => navigator.clipboard.readText()), 'https://arxiv.org/abs/2307.03172');
  assert.strictEqual(await calls('open_source'), 2, '복사는 열지 않는다');
  // 서재의 파일은 글자로만
  await page.evaluate(() => {
    window.__cards = [{ ...window.__card, id: 'f1', sources: [{ title: '자료', locator: '/서재/자료/논문.pdf', quote: '구절' }] }];
    window.__emit('collected', { added: 1, error: null });
  });
  await page.waitForTimeout(200);
  assert.match(await page.textContent('#cards .url'), /^\/서재\/자료\/논문\.pdf$/);
  assert.strictEqual(await page.$('#cards .url button'), null);
  const listed = await calls('list_cards');

  // 3) 멈춰 있을 때 수집이 끝나면 바로 그린다. 실패 알림은 한 번만 보인다
  await page.evaluate(() => {
    window.__cards = [{ ...window.__card, id: 'c2', kind: 'counter', about: '반론 자료' }, window.__card];
    window.__emit('collected', { added: 1, error: '자동 수집: 인증이 끊겼습니다. 다시 연결해 주세요' });
  });
  await page.waitForTimeout(300);
  assert.strictEqual(await calls('list_cards'), listed + 1);
  assert.match(await page.textContent('#cards'), /반론 자료/);
  assert.match(await page.textContent('#notice'), /인증이 끊겼습니다/);
  if (process.argv[2]) await page.screenshot({ path: process.argv[2] });
  await page.click('.cm-content');
  await page.keyboard.type(' 더', { delay: 60 });
  await page.waitForTimeout(6500);
  assert.strictEqual(await page.textContent('#notice'), '', '알림은 한 번만');

  // 3-1) 사라진 알림은 지난 알림에 새것부터 남아 있다. 보인 것과 맡아 둔 것을 두 번 적지 않는다
  const past = () => page.$$eval('#past li div', (ls) => ls.map((l) => l.textContent));
  assert.strictEqual(await page.getAttribute('#past', 'open'), null, '접혀 있다');
  const said = await past();
  assert.match(said[0], /인증이 끊겼습니다/);
  assert.match(said[1], /주소를 복사했습니다/);
  assert.match(said[2], /브라우저를 열지 못했습니다/);
  assert.strictEqual(said.length, 3);
  assert.doesNotMatch(await page.locator('#past li').first().textContent(), /번/, '한 번 온 것은 한 번으로 센다');
  // 쓰는 중에 겹쳐 온 알림도 묻히지 않고, 멈춘 뒤에 그려진다
  await page.click('.cm-content');
  await page.keyboard.type('더');
  await page.evaluate(() => {
    window.__emit('collected', { added: 0, error: '첫째 <img src=x>' });
    window.__emit('suggested', { error: '둘째' });
  });
  await page.keyboard.type('더');
  assert.strictEqual((await past()).length, 3, '쓰는 동안은 그대로');
  await page.waitForTimeout(5200);
  assert.deepStrictEqual((await past()).slice(0, 2), ['둘째', '첫째 <img src=x>']);
  assert.strictEqual(await page.textContent('#notice'), '둘째');
  assert.doesNotMatch(await page.locator('#past li').first().textContent(), /번/);
  await page.click('#tab-info');
  await page.click('#past summary');
  await page.click('#past button');
  assert.match(await page.evaluate(() => navigator.clipboard.readText()), /^\d+\/\d+ \d\d:\d\d  .*브라우저를.*\n.*\n.*\n.*첫째 <img src=x>\n.*둘째$/);
  if (process.argv[2]) await page.screenshot({ path: process.argv[2].replace(/(\.png)?$/, '-past.png') });
  // 다른 글을 열어도 남는다
  await page.evaluate(() => window.yeobaek.openPath('/다른.txt'));
  assert.strictEqual((await past()).length, 5);
  await page.evaluate(() => window.yeobaek.openPath('/x.txt'));

  await browser.close();
  console.log('ALL OK');
})().catch((e) => { console.error(e); process.exit(1); });
