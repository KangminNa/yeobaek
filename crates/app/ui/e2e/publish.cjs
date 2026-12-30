// 발행 시험: 처음에는 올릴 곳(저장소, 이름)을 묻고, 다음부터는 올라갈 모습과 점검을 보인다. 누르기 전에는 올리지 않는다.
// 작성 기록은 처음에 켜져 있고 끄면 다시 만든다. 올린 뒤에는 열리는지 스스로 본다. 내리기는 두 번 눌러야 한다. 실패하면 까닭을 말하고 다시 누를 수 있다.
// Tauri 백엔드는 가짜다. 실행: ui에서 `npm run dev`를 띄운 뒤 `node e2e/publish.cjs [스크린샷 경로]`.
const assert = require('assert');
const { start, menu } = require('./lib/app.cjs');

(async () => {
  const { browser, page } = await start({ height: 1200 });
  await page.clock.install();
  await page.addInitScript(() => {
    const { opened } = window.__fake;
    const bad = '<img src=x onerror="window.__xss=1">';
    const post = { id: 'p1', title: `옛 글 ${bad}`, date: '2026-12-20', updated: null, url: 'https://kim.github.io/2026-12-20/' };
    const view = { repo: '', name: '', author: '', pick: { process: true, sources: true, tokens: true }, support: '', support_here: true, site: null, posts: [], here: null, title: '나무 이야기', about: '' };
    Object.assign(window, { __view: view, __live: false, __fail: null, __changed: 0 });
    window.__fake.install(async (cmd, args) => {
      if (cmd === 'publish_view') return { ...view };
      if (cmd === 'publish_setup') {
        if (window.__fail) throw window.__fail;
        Object.assign(view, { repo: 'https://github.com/kim/kim.github.io', name: args.name, author: args.author, support: args.support, site: 'https://kim.github.io/' });
        return { ...view };
      }
      if (cmd === 'publish_preview')
        return {
          page: `<!DOCTYPE html><body><h1>${args.ask.title}</h1><p>${args.ask.pick.tokens ? 'AI에 쓴 토큰 82만' : ''}</p><script>parent.__xss=1</script></body>`,
          audit: { sentences: 3, changed: window.__changed, examples: [] }, blanks: [bad], before: [],
        };
      if (cmd === 'publish_doc') {
        await new Promise((r) => setTimeout(r, 200));
        if (window.__fail) throw window.__fail;
        view.here = 'p2';
        view.posts = [{ ...post, id: 'p2', title: args.ask.title, date: '2026-12-29' }, post];
        return { ...view };
      }
      if (cmd === 'publish_remove') {
        view.posts = view.posts.filter((p) => p.id !== args.id);
        if (view.here === args.id) view.here = null;
        return { ...view };
      }
      if (cmd === 'publish_live') return window.__live;
      if (cmd === 'open_doc') return opened(args, { title: '나무 이야기', text: '본문' });
      if (cmd === 'record_edits') return { weight: 1, signals: 0, out_of_sync: false, now: null, cards: null, review: null };
      if (cmd === 'set_review') return { on: false, claims: [], waiting: 0 };
      return null;
    });
  });
  await page.goto('/');
  const shot = async (n) => process.argv[2] && (await page.screenshot({ path: `${process.argv[2]}.${n}.png` }));
  const calls = (cmd) => page.evaluate((cmd) => window.__calls.filter((c) => c.cmd === cmd).map((c) => c.args), cmd);
  const said = (re) => page.waitForFunction((re) => new RegExp(re).test(document.querySelector('#publish .setup-msg').textContent), re);
  const button = (name) => page.locator(`#publish button:visible:has-text("${name}")`).first();
  const main = page.locator('#publish .publish-page > section .convert-actions .primary:visible');
  assert.ok(await page.isHidden('#publish-open'), '글을 열기 전에는 없다');
  await page.evaluate(() => window.yeobaek.openPath('/서재/글/나무 이야기/본문.txt'));
  await page.waitForSelector('#publish-open:not([hidden])', { state: 'attached' });
  await page.click('.cm-content');
  await page.keyboard.type('x');
  await menu(page, '#publish-open');

  // 처음: 올릴 곳을 묻는다. 실패하면 적은 것이 남는다
  await page.waitForSelector('.publish-place:visible');
  assert.deepStrictEqual(await calls('publish_preview'), []);
  assert.ok(await page.evaluate(() => document.querySelector('main').inert));
  await button('GitHub에서 새 저장소 만들기').click();
  assert.deepStrictEqual(await calls('publish_open'), [{ what: 'new' }]);
  await page.fill('[aria-label="저장소 주소"]', 'https://github.com/kim/kim.github.io');
  await page.fill('[aria-label="페이지 이름"]', '나무 옆에서');
  await shot('place');
  await page.evaluate(() => (window.__fail = '저장소를 찾지 못했습니다'));
  await main.click();
  await said('찾지 못했습니다');
  assert.strictEqual(await page.inputValue('[aria-label="페이지 이름"]'), '나무 옆에서');
  await page.evaluate(() => (window.__fail = null));
  await main.click();

  // 그다음: 이 글의 모습과 점검. 누르기 전에는 올리지 않는다
  await page.frameLocator('#publish iframe').locator('h1:has-text("나무 이야기")').waitFor();
  assert.strictEqual(await page.getAttribute('#publish iframe', 'sandbox'), '');
  assert.match(await page.textContent('#publish .convert-audit'), /문장 3개 확인 · 문장 변경 0곳/);
  assert.match(await page.textContent('#publish .convert-lists'), /채워야 할 빈칸/);
  assert.deepStrictEqual(await page.$$eval('.publish-picks input', (l) => l.map((i) => i.checked)), [true, true, true]);
  const order = await page.evaluate(() => window.__calls.map((c) => c.cmd));
  assert.ok(order.indexOf('record_edits') < order.indexOf('publish_preview'), '쓴 것을 먼저 보낸다');
  await page.uncheck('.publish-picks label:has-text("토큰") input');
  assert.ok(await main.isDisabled(), '새로 만들 때까지 잠근다');
  await page.clock.runFor(400);
  await page.frameLocator('#publish iframe').locator('p:not(:has-text("토큰"))').waitFor({ state: 'attached' });
  await page.fill('[aria-label="소개"]', '골목의 여름');
  await page.clock.runFor(400);
  await page.waitForFunction(() => !document.querySelector('#publish .convert-actions .primary:not(.publish-place *)').disabled);
  assert.deepStrictEqual(await calls('publish_doc'), []);

  // 올리지 못하면 까닭을 말하고 그대로 다시 누를 수 있다
  await page.evaluate(() => (window.__fail = 'GitHub에 로그인되어 있지 않습니다'));
  await main.click();
  assert.ok(await main.isDisabled());
  await page.keyboard.press('Escape');
  assert.ok(await page.isVisible('#publish'), '올리는 동안에는 닫히지 않는다');
  await page.clock.runFor(300);
  await said('로그인되어 있지 않습니다');
  await page.evaluate(() => (window.__fail = null));
  await main.click();
  await page.clock.runFor(300);
  await page.waitForSelector('.publish-state');
  const sent = (await calls('publish_doc')).at(-1);
  assert.deepStrictEqual([sent.path, sent.ask.title, sent.ask.about, sent.ask.pick, sent.ask.support], ['/서재/글/나무 이야기/본문.txt', '나무 이야기', '골목의 여름', { process: true, sources: true, tokens: false }, true]);

  // 처음이면 Pages 켜는 법을 보이고, 열릴 때까지 스스로 다시 본다
  assert.match(await page.textContent('.publish-state'), /열리는지 보는 중/);
  await page.waitForSelector('.publish-help:visible');
  await button('저장소의 Pages 설정').click();
  assert.deepStrictEqual((await calls('publish_open')).at(-1), { what: 'pages' });
  await shot('sent');
  await page.clock.runFor(10500);
  const looked = (await calls('publish_live')).length;
  assert.ok(looked >= 2, String(looked));
  await page.evaluate(() => (window.__live = true));
  await page.clock.runFor(10500);
  await page.waitForFunction(() => /웹에서 열립니다/.test(document.querySelector('.publish-state').textContent));
  assert.ok(await page.isHidden('.publish-help'));
  await button('글 열기').click();
  assert.deepStrictEqual((await calls('publish_open')).at(-1), { what: 'p2' });
  const done = (await calls('publish_live')).length;
  await page.clock.runFor(30000);
  assert.strictEqual((await calls('publish_live')).length, done, '열린 뒤에는 그만 본다');
  assert.strictEqual(await main.textContent(), '고쳐 발행');

  // 올린 글: 제목은 글자로만, 내리기는 두 번
  await page.click('#publish details summary');
  assert.strictEqual(await page.locator('.publish-posts li').count(), 2);
  assert.strictEqual(await page.locator('#publish .publish-posts img, #publish .convert-lists img').count(), 0);
  const down = page.locator('.publish-posts li').nth(1).locator('button').nth(1);
  await down.click();
  assert.deepStrictEqual(await calls('publish_remove'), []);
  assert.match(await down.textContent(), /지난 기록에는 남습니다/);
  await down.click();
  await said('내렸습니다');
  assert.deepStrictEqual((await calls('publish_remove')).map((a) => a.id), ['p1']);

  // 후원 링크: 주소를 적기 전에는 고를 것이 없다. 적으면 올린 글에도 붙고, 이 글만 끌 수 있고, 맞는지 열어 볼 수 있다
  assert.strictEqual(await page.locator('.publish-support input').count(), 0);
  await button('후원 링크 달기').click();
  assert.ok(await page.evaluate(() => document.activeElement.getAttribute('aria-label') === '후원 주소'));
  await page.fill('[aria-label="후원 주소"]', 'https://github.com/sponsors/kim');
  await shot('support');
  assert.strictEqual(await main.textContent(), '저장');
  await main.click();
  await page.waitForSelector('.publish-support [role="status"]:has-text("이미 올린 글에도 반영했습니다")');
  assert.strictEqual((await calls('publish_setup')).at(-1).support, 'https://github.com/sponsors/kim');
  await button('github.com/sponsors/kim').click();
  assert.deepStrictEqual((await calls('publish_open')).at(-1), { what: 'support' });
  assert.ok(await page.isChecked('.publish-support input'));
  await page.uncheck('.publish-support input');
  await page.clock.runFor(400);
  await page.waitForFunction(() => !document.querySelector('#publish .convert-actions .primary:not(.publish-place *)').disabled);
  assert.strictEqual((await calls('publish_preview')).at(-1).ask.support, false);
  await shot('support-on');

  // 문장이 달라졌으면 누를 수 없다
  await page.evaluate(() => (window.__changed = 2));
  await page.fill('[aria-label="소개"]', '다시');
  await page.clock.runFor(400);
  await page.waitForFunction(() => /문장 변경 2곳/.test(document.querySelector('#publish .convert-audit').textContent));
  assert.ok(await main.isDisabled());

  // 저장소를 바꾸다 그만두면 글로 돌아온다. 닫으면 뒤의 화면이 풀린다
  await button('저장소와 이름 바꾸기').click();
  assert.strictEqual(await page.inputValue('[aria-label="저장소 주소"]'), 'https://github.com/kim/kim.github.io');
  await button('그만두기').click();
  assert.ok(await page.isVisible('#publish iframe'));
  await page.keyboard.press('Escape');
  assert.ok(await page.isHidden('#publish'));
  assert.strictEqual(await page.evaluate(() => document.querySelector('main').inert), false);
  assert.strictEqual(await page.evaluate(() => window.__xss), undefined);
  await browser.close();
  console.log('publish: ok');
})().catch((e) => {
  console.error(e);
  process.exit(1);
});
