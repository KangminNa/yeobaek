// 자료원 시험: 위 막대의 "자료원"으로 연다. 켜고 끄기와 하루 횟수는 바꾸면 바로 저장하고, 끄면 횟수와 연결 확인을 못 누른다.
// 저장이 실패하면 저장된 값으로 되돌린다. 연결 확인이 실패하면 까닭과 "마지막 결과"를 다시 읽는다. 글은 HTML이 아니다. Esc로 닫는다.
// Tauri 백엔드는 가짜다. 실행: ui에서 `npm run dev`를 띄운 뒤 `node e2e/sources.cjs [스크린샷 경로]`.
const { chromium } = require('playwright');
const assert = require('assert');

(async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  page.on('pageerror', (e) => console.log('PAGE ERROR', e.message));
  await page.addInitScript(() => {
    window.__calls = [];
    window.__fail = null;
    let id = 0;
    const src = (id, name, about) => ({ id, name, about, home: `https://${id}.org`, custom: false, watchable: id === 'my-1', every_hours: 0, waiting: 0, on: true, per_day: 200, today: { searches: 3, lookups: 5, last: null } });
    const v = [src('crossref', 'Crossref', '논문 <img src=x onerror="window.__xss=1">'), src('arxiv', 'arXiv', '초고'), src('my-1', '나무 소식', '직접 등록한 RSS')];
    const copy = () => JSON.parse(JSON.stringify(v));
    window.__TAURI_INTERNALS__ = {
      transformCallback: () => ++id,
      invoke: async (cmd, args) => {
        window.__calls.push({ cmd, args: JSON.parse(JSON.stringify(args ?? {})) });
        if (cmd === 'plugin:event|listen') return 1;
        if (cmd === 'sources_view') return copy();
        const s = v.find((x) => x.id === args?.id);
        if (cmd === 'save_source') {
          if (window.__fail) throw window.__fail;
          Object.assign(s, { on: args.on, per_day: args.perDay, every_hours: args.everyHours });
          return copy();
        }
        if (cmd === 'check_source') {
          s.today.lookups++;
          s.today.last = { at_ms: Date.now(), error: window.__fail };
          if (window.__fail) throw window.__fail;
          return copy();
        }
        return null;
      },
    };
  });
  await page.goto('http://localhost:1420');
  const saves = () => page.evaluate(() => window.__calls.filter((c) => c.cmd === 'save_source').map((c) => c.args));
  const A = '[data-source=arxiv]';
  const C = '[data-source=crossref]';
  const msg = (s, re) => page.waitForFunction(([s, re]) => new RegExp(re).test(document.querySelector(`${s} .setup-msg`).textContent), [s, re]);

  await page.click('#sources-open');
  await page.waitForSelector(A);
  assert.strictEqual(await page.$('#sources img'), null, '글은 HTML이 아니다');
  assert.match(await page.textContent(`${A} .setup-state`), /오늘 찾기 3\/200번 · 출처 확인 5번 · 아직 부른 적 없음/);

  // 하루 횟수: 범위 밖은 맞춰서, 숫자가 아니면 보내지 않는다
  await page.fill(`${A} input[type=number]`, '5000');
  await page.press(`${A} input[type=number]`, 'Tab');
  await msg(A, '저장했습니다');
  assert.deepStrictEqual(await saves(), [{ id: 'arxiv', on: true, perDay: 1000, everyHours: 0 }]);
  assert.strictEqual(await page.inputValue(`${A} input[type=number]`), '1000');
  await page.fill(`${A} input[type=number]`, '');
  await page.press(`${A} input[type=number]`, 'Tab');
  await msg(A, '숫자를 적어');
  assert.strictEqual((await saves()).length, 1);
  assert.strictEqual(await page.inputValue(`${A} input[type=number]`), '1000');

  // 끄기: 키보드로도 된다. 다른 자료원은 그대로
  await page.focus(`${A} input[type=checkbox]`);
  await page.keyboard.press('Space');
  await msg(A, '아무것도 보내지 않습니다');
  assert.deepStrictEqual((await saves()).at(-1), { id: 'arxiv', on: false, perDay: 1000, everyHours: 0 });
  assert.strictEqual(await page.isDisabled(`${A} button`), true);
  assert.strictEqual(await page.isDisabled(`${C} button`), false);

  // 연결 확인: 성공, 실패
  await page.click(`${C} button`);
  await msg(C, '연결됩니다');
  assert.match(await page.textContent(`${C} .setup-state`), /출처 확인 6번 · 마지막 .* 성공/);
  if (process.argv[2]) await page.screenshot({ path: process.argv[2] });
  await page.evaluate(() => (window.__fail = '시간 초과'));
  await page.click(`${C} button`);
  await msg(C, '연결하지 못했습니다: 시간 초과');
  await page.waitForFunction((s) => /실패\(시간 초과\)/.test(document.querySelector(`${s} .setup-state`).textContent), C);

  // 새 글 가져오기: 등록한 곳에만 있다. 고르면 바로 저장하고, 그만두면 알린다
  const M = '[data-source=my-1]';
  await page.evaluate(() => (window.__fail = null));
  assert.strictEqual(await page.locator(`${A} select`).count(), 0);
  assert.strictEqual(await page.inputValue(`${M} select`), '0', '처음에는 가져오지 않는다');
  await page.selectOption(`${M} select`, '6');
  await msg(M, '앞으로 올라오는 글부터');
  assert.deepStrictEqual((await saves()).at(-1), { id: 'my-1', on: true, perDay: 200, everyHours: 6 });
  assert.match(await page.textContent(`${M} .setup-state`), /새 글 0개 모아 둠/);
  await page.click(`${M} input[type=checkbox]`);
  await msg(M, '껐습니다');
  assert.deepStrictEqual((await saves()).at(-1), { id: 'my-1', on: false, perDay: 200, everyHours: 6 });
  assert.strictEqual(await page.isDisabled(`${M} select`), true);
  await page.click(`${M} input[type=checkbox]`);
  await page.selectOption(`${M} select`, '0');
  await msg(M, '그만 가져옵니다');
  await page.evaluate(() => (window.__fail = '시간 초과'));

  // 저장 실패: 켜진 채로 되돌린다
  await page.click(`${C} input[type=checkbox]`);
  await page.waitForFunction((s) => document.querySelector(`${s} .setup-msg`).textContent === '시간 초과', C);
  assert.strictEqual(await page.isChecked(`${C} input[type=checkbox]`), true);

  await page.keyboard.press('Escape');
  assert.strictEqual(await page.isVisible('#sources'), false);
  assert.strictEqual(await page.evaluate(() => document.activeElement.id), 'sources-open');
  assert.strictEqual(await page.evaluate(() => window.__xss), undefined);
  await browser.close();
  console.log('ALL OK');
})().catch((e) => { console.error(e); process.exit(1); });
