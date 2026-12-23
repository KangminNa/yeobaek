// 자료원 직접 등록 시험: 주소를 넣고 불러와 본 뒤에만 등록할 수 있다. 고치면 다시 불러와야 한다. JSON은 읽을 칸을 고른다.
// 키는 등록하거나 닫으면 칸에서 사라진다. 지우기는 두 번 눌러야 한다. 받은 글은 HTML이 아니다.
// Tauri 백엔드는 가짜다. 실행: ui에서 `npm run dev`를 띄운 뒤 `node e2e/register.cjs [스크린샷 경로]`.
const { chromium } = require('playwright');
const assert = require('assert');

(async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 1280, height: 1500 } });
  page.on('pageerror', (e) => console.log('PAGE ERROR', e.message));
  await page.addInitScript(() => {
    window.__calls = [];
    let id = 0;
    const today = { searches: 0, lookups: 0, last: null };
    let v = [{ id: 'arxiv', name: 'arXiv', about: '초고', home: 'https://arxiv.org', custom: false, watchable: false, every_hours: 0, waiting: 0, on: true, per_day: 200, today }];
    const copy = () => JSON.parse(JSON.stringify(v));
    const evil = '<img src=x onerror="window.__xss=1">';
    window.__TAURI_INTERNALS__ = {
      transformCallback: () => ++id,
      invoke: async (cmd, args) => {
        args = JSON.parse(JSON.stringify(args ?? {}));
        window.__calls.push({ cmd, args });
        if (cmd === 'plugin:event|listen') return 1;
        if (cmd === 'sources_view') return copy();
        if (cmd === 'inspect_source') {
          const d = args.draft;
          if (d.url.includes('bad')) throw 'HTTP 404';
          if (d.url.includes('slow')) await new Promise((r) => setTimeout(r, 400));
          if (!d.url.includes('api')) return { draft: { ...d, name: d.name || '나무 소식', url: 'https://a.kr/rss' }, lists: [], samples: [{ title: evil, url: '', text: '그늘은 보도를 식힌다' }] };
          const f = (path, sample) => ({ path, sample });
          return {
            draft: { ...d, kind: 'json', name: d.name || 'api.kr', map: { list: 'rows', title: 'NM', link: '', text: [] } },
            lists: [
              { path: 'rows', count: 9, fields: [f('NM', '서울'), f('YR', '2024'), f('DT', '9331828'), f('link', 'https://x.kr/1')] },
              { path: 'notes', count: 2, fields: [f('t', '주석 ' + evil)] },
            ],
            samples: [],
          };
        }
        if (cmd === 'add_source') {
          v.push({ id: 'my-1', name: args.draft.name, about: '직접 등록한 곳', home: args.draft.url, custom: true, watchable: false, every_hours: 0, waiting: 0, on: true, per_day: 200, today });
          return copy();
        }
        if (cmd === 'remove_source') {
          v = v.filter((s) => s.id !== args.id);
          return copy();
        }
        return null;
      },
    };
  });
  await page.goto('http://localhost:1420');
  const N = '#source-new';
  const calls = (cmd) => page.evaluate((cmd) => window.__calls.filter((c) => c.cmd === cmd).map((c) => c.args), cmd);
  const msg = (re) => page.waitForFunction(([s, re]) => new RegExp(re).test(document.querySelector(`${s} .setup-msg`).textContent), [N, re]);
  const load = () => page.click(`${N} button[type=submit]`);
  const save = page.locator(`${N} button.primary`);

  await page.click('#sources-open');
  await page.waitForSelector('[data-source=arxiv]');
  assert.strictEqual(await save.count(), 0, '불러오기 전에는 등록할 수 없다');
  assert.strictEqual(await page.locator('[data-source=arxiv] button.link').count(), 0, '들어 있는 곳은 못 지운다');

  await page.fill(`${N} [name=url]`, 'https://bad.kr/');
  await load();
  await msg('불러오지 못했습니다: HTTP 404');
  assert.strictEqual(await save.count(), 0);

  // RSS: 이름은 피드 제목으로. 불러온 뒤 주소를 고치면 등록 단추가 사라진다
  await page.fill(`${N} [name=url]`, 'https://a.kr/');
  await load();
  await msg('아직 등록하지 않았습니다');
  assert.strictEqual(await page.inputValue(`${N} [name=name]`), '나무 소식');
  assert.strictEqual(await page.$(`${N} img`), null, '글은 HTML이 아니다');
  await page.fill(`${N} [name=url]`, 'https://a.kr/slow');
  assert.strictEqual(await save.count(), 0);
  // 불러오는 사이에 고치면 늦게 온 답을 쓰지 않는다
  await load();
  await page.fill(`${N} [name=url]`, 'https://b.kr/');
  await page.waitForTimeout(600);
  assert.strictEqual(await save.count(), 0);
  assert.strictEqual((await calls('add_source')).length, 0, '누르지 않으면 등록되지 않는다');

  // JSON과 키: 검색어 칸은 {q}가 있을 때만
  assert.strictEqual(await page.isVisible(`${N} [name=query]`), false);
  await page.fill(`${N} [name=url]`, 'https://api.kr/s?apiKey={key}&q={q}');
  assert.strictEqual(await page.isVisible(`${N} [name=query]`), true);
  await page.fill(`${N} [name=query]`, '인구');
  await page.fill(`${N} [name=name]`, '인구 통계');
  await page.click(`${N} summary`);
  await page.fill(`${N} [name=key]`, 'SECRETKEY1');
  await load();
  await page.waitForSelector(`${N} .source-texts`);
  await page.check(`${N} .source-texts input[value=DT]`);
  await page.check(`${N} .source-texts input[value=YR]`);
  assert.strictEqual(await page.textContent(`${N} .source-preview`), '인용될 글: 서울, 2024, 9331828');
  await page.selectOption(`${N} select[aria-label="주소 칸"]`, 'link');
  if (process.argv[2]) await page.screenshot({ path: process.argv[2] });
  await save.click();
  await msg('등록했습니다');
  const [a] = await calls('add_source');
  assert.strictEqual(a.key, 'SECRETKEY1');
  assert.deepStrictEqual(a.draft, { name: '인구 통계', kind: 'json', url: 'https://api.kr/s?apiKey={key}&q={q}', header: null, map: { list: 'rows', title: 'NM', link: 'link', text: ['YR', 'DT'] } });
  assert.strictEqual(await page.inputValue(`${N} [name=key]`), '', '키를 화면에 남기지 않는다');

  // 지우기: 한 번으로는 지워지지 않고, 다른 곳을 누르면 처음으로
  const del = page.locator('[data-source=my-1] button.link');
  await del.click();
  assert.match(await del.textContent(), /정말 지우기/);
  await page.focus(`${N} [name=url]`);
  assert.strictEqual(await del.textContent(), '지우기');
  assert.strictEqual((await calls('remove_source')).length, 0);
  await del.click();
  await del.click();
  await msg('인구 통계: 지웠습니다');
  assert.deepStrictEqual(await calls('remove_source'), [{ id: 'my-1' }]);
  assert.strictEqual(await page.locator('[data-source=my-1]').count(), 0);

  // 닫으면 넣던 키도 지운다
  await page.fill(`${N} [name=key]`, 'SECRETKEY2');
  await page.keyboard.press('Escape');
  assert.strictEqual(await page.inputValue(`${N} [name=key]`), '');
  assert.strictEqual(await page.evaluate(() => window.__xss), undefined);
  await browser.close();
  console.log('ALL OK');
})().catch((e) => { console.error(e); process.exit(1); });
