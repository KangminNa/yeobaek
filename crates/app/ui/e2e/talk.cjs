// 말로 자료원 바꾸기 시험: 제안을 받기만 해서는 아무것도 바뀌지 않고, 누른 것만 바뀐다. 지우기와 등록은 "모두 적용"에 들지 않는다.
// 등록 제안은 직접 등록 칸을 채울 뿐이다. 닫은 뒤 늦게 온 답은 보이지 않는다. 모델의 글은 HTML이 아니다.
// Tauri 백엔드는 가짜다. 실행: ui에서 `npm run dev`를 띄운 뒤 `node e2e/talk.cjs [스크린샷 경로]`.
const { chromium } = require('playwright');
const assert = require('assert');

(async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 1280, height: 1300 } });
  page.on('pageerror', (e) => console.log('PAGE ERROR', e.message));
  await page.addInitScript(() => {
    window.__calls = [];
    let id = 0;
    const src = (id, name, custom) => ({ id, name, about: '', home: 'https://a.kr', custom, watchable: custom, every_hours: 0, waiting: 0, on: true, per_day: 200, today: { searches: 0, lookups: 0, last: null } });
    let v = [src('arxiv', 'arXiv', false), src('my-1', '나무 소식', true), src('my-2', '옛 블로그', true)];
    const copy = () => JSON.parse(JSON.stringify(v));
    const ch = (action, id, name, value = 0, url = '') => ({ action, id, name, value, url });
    window.__TAURI_INTERNALS__ = {
      transformCallback: () => ++id,
      invoke: async (cmd, args) => {
        args = JSON.parse(JSON.stringify(args ?? {}));
        window.__calls.push({ cmd, args });
        if (cmd === 'plugin:event|listen') return 1;
        if (cmd === 'sources_view') return copy();
        if (cmd === 'plan_sources') {
          if (args.ask.includes('느린')) await new Promise((r) => setTimeout(r, 400));
          if (args.ask.includes('키')) throw '키처럼 보이는 글이 있어 보내지 않았습니다';
          return {
            changes: [ch('off', 'arxiv', 'arXiv'), ch('every', 'my-1', '나무 소식', 24), ch('per_day', 'my-1', '나무 소식', 20), ch('remove', 'my-2', '옛 블로그'), ch('add', '', '도시숲', 0, 'https://b.kr/rss')],
            dropped: ['목록에 없는 자료원을 바꾸자는 제안을 버렸습니다'],
            note: '<img src=x onerror="window.__xss=1">', model: 'echo', usage: { input: 10, output: 5 },
          };
        }
        if (cmd === 'save_source') {
          Object.assign(v.find((x) => x.id === args.id), { on: args.on, per_day: args.perDay, every_hours: args.everyHours });
          return copy();
        }
        if (cmd === 'remove_source') {
          v = v.filter((x) => x.id !== args.id);
          return copy();
        }
        if (cmd === 'inspect_source') return { draft: args.draft, lists: [], samples: [] };
        return null;
      },
    };
  });
  await page.goto('http://localhost:1420');
  const T = '#source-talk';
  const wrote = () => page.evaluate(() => window.__calls.filter((c) => ['save_source', 'remove_source', 'add_source'].includes(c.cmd)).map((c) => [c.cmd, c.args.id]));
  const said = (re) => page.waitForFunction((re) => new RegExp(re).test(document.querySelector('#source-talk .setup-msg').textContent), re);
  const ask = async (t) => { await page.fill(`${T} textarea`, t); await page.click(`${T} button[type=submit]`); };

  await page.click('#sources-open');
  await page.waitForSelector('[data-source=my-2]');
  await ask('키는 1234');
  await said('보내지 않았습니다');

  await ask('이것저것 바꿔 줘');
  await said('아직 바뀐 것은 없습니다');
  assert.deepStrictEqual(await wrote(), [], '받기만 해서는 바뀌지 않는다');
  const text = await page.textContent(`${T} .source-plan`);
  for (const t of ['arXiv: 끄기', '안 함 → 하루마다', '200번 → 20번', '옛 블로그: 지우기', 'https://b.kr/rss', '제안을 버렸습니다']) assert.ok(text.includes(t), t);
  assert.strictEqual(await page.$(`${T} img`), null);
  if (process.argv[2]) await page.screenshot({ path: process.argv[2] });

  // 모두 적용: 켜기·횟수·주기만. 같은 자료원의 두 제안이 서로를 지우지 않는다
  await page.click(`${T} button:has-text("3개 모두 적용")`);
  await page.waitForFunction(() => document.querySelector('[data-source=arxiv] input[type=checkbox]').checked === false && document.querySelector('[data-source=my-1] input[type=number]').value === '20');
  assert.deepStrictEqual(await wrote(), [['save_source', 'arxiv'], ['save_source', 'my-1'], ['save_source', 'my-1']]);
  assert.strictEqual(await page.inputValue('[data-source=my-1] select'), '24');
  await said('^누른 것만 바꿨습니다');
  assert.strictEqual(await page.locator('[data-source=my-2]').count(), 1, '지우기는 따로 누른다');

  await page.click(`${T} li button:has-text("지우기")`);
  await page.waitForFunction(() => !document.querySelector('[data-source=my-2]'));

  // 등록 제안: 칸을 채우고 불러와 보기까지만
  await page.click(`${T} button:has-text("등록 칸에 넣기")`);
  await page.waitForSelector('#source-new button.primary');
  assert.strictEqual(await page.inputValue('#source-new [name=url]'), 'https://b.kr/rss');
  assert.strictEqual(await page.inputValue('#source-new [name=name]'), '도시숲');
  assert.ok(!(await wrote()).some(([c]) => c === 'add_source'));

  // 닫은 뒤 늦게 온 답은 버린다
  await ask('느린 부탁');
  await page.keyboard.press('Escape');
  await page.waitForTimeout(600);
  await page.click('#sources-open');
  assert.strictEqual(await page.textContent(`${T} .source-plan`), '');
  assert.strictEqual(await page.evaluate(() => window.__xss), undefined);
  await browser.close();
  console.log('ALL OK');
})().catch((e) => { console.error(e); process.exit(1); });
