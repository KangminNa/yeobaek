// 이 글에 쓴 토큰: 접어 두어도 합이 보이고, 쓰임마다 나뉘고, AI를 부르면 바로 는다. 다른 글의 알림과 늦은 답은 섞이지 않는다.
const assert = require('node:assert');
const { start, unfold } = require('./lib/app.cjs');

(async () => {
  const { browser, page } = await start({ at: { tab: 'info' } });
  await page.addInitScript(() => {
    window.__spent = { total: 0, cached: 0, rows: [], before: 0 };
    window.__fake.install(async (cmd, args) => {
      if (cmd === 'open_doc') return window.__fake.opened(args, { text: '글이다.' });
      if (cmd === 'spent_view') return window.__spent;
      return null;
    });
    window.__initial = '/여백/글/첫째/본문.txt';
  });
  await page.goto('/');
  await page.waitForSelector('#spent-section:not([hidden])');
  await unfold(page, 'spent-section');
  await page.waitForFunction(() => document.querySelector('#spent').textContent.includes('아직 없습니다'));
  assert.equal(await page.textContent('#spent-total'), '');

  const spend = (v, path) =>
    page.evaluate(([v, path]) => { window.__spent = v; window.__emit('spent', path); }, [v, path]);
  const some = {
    total: 823_400, cached: 1_200_000, before: 3_400,
    rows: [
      { job: 'collect', auto: true, calls: 12, failed: 1, tokens: 700_000 },
      { job: 'suggest', auto: false, calls: 2, failed: 0, tokens: 110_000 },
      { job: 'make', auto: false, calls: 1, failed: 0, tokens: 10_000 },
    ],
  };
  // 다른 글에 든 것이면 이 글의 칸은 그대로다
  await spend(some, '/여백/글/둘째/본문.txt');
  await page.waitForTimeout(150);
  assert.equal(await page.textContent('#spent-total'), '');

  await spend(some, '/여백/글/첫째/본문.txt');
  await page.waitForFunction(() => document.querySelector('#spent-total').textContent === ' 82만');
  assert.deepEqual(await page.$$eval('#spent li', (l) => l.map((x) => x.textContent)), [
    '자료 찾기 자동 12번(실패 1)70만',
    '추천 글 직접 2번11만',
    'AI에게 쓰기 직접 1번1만',
    '구분하지 않은 것 이전 버전에서3,400',
  ]);
  assert.match(await page.textContent('#spent'), /캐시 120만\)은 뺐습니다/);
  if (process.argv[2]) await (await page.$('#info')).screenshot({ path: process.argv[2] });

  // 접어도 합은 보인다
  await page.click('#spent-section .fold > summary');
  assert.ok(await page.isVisible('#spent-total'));
  assert.ok(!(await page.isVisible('#spent li')));

  // 쓰는 중에 온 것은 멈춘 뒤에 그린다
  await page.click('.cm-content');
  await page.keyboard.type('a');
  await spend({ ...some, total: 900_000 }, '/여백/글/첫째/본문.txt');
  await page.waitForTimeout(300);
  assert.equal(await page.textContent('#spent-total'), ' 82만');
  await page.waitForFunction(() => document.querySelector('#spent-total').textContent === ' 90만', null, { timeout: 8000 });

  await browser.close();
  console.log('ALL OK');
})().catch((e) => { console.error(e); process.exit(1); });
