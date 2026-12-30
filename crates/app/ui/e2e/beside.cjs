// 같이 쓰기 시험: 켜면 왼쪽에서 내가 쓰는 동안 오른쪽에 AI가 쓰는 글이 온 대로 보인다. 본문은 "본문에 넣기"를 눌러야 바뀐다.
// 켜면 추천 글 대신 보인다. 글이 늘어도 아래의 자료 줄은 밀리지 않는다. 안 보이는 동안(다른 탭)에는 쉰다.
// Tauri 백엔드는 가짜다. 실행: ui에서 `npm run dev`를 띄운 뒤 `node e2e/beside.cjs [스크린샷 경로]`.
const assert = require('assert');
const { start, side } = require('./lib/app.cjs');

const HERE = '그해 여름 골목은 유난히 더웠다. 나무가 없어서 그랬을 것이다.';
const TEXT = `우리 동네 느티나무가 지난봄에 베였다. 그 자리는 이제 주차장이다.\n\n${HERE}`;
const MINE = '담장 밑은 한낮에도 서늘했다. 그늘은 볕보다 2.3도 낮았다[1].\n\n[1] 가로수와 기온, https://a.example/1';

function fake({ TEXT, HERE }) {
  const { now, opened } = window.__fake;
  const t = (window.__t = { doc: TEXT, on: false, running: false, resting: null, turns: [] });
  const card = {
    id: 'c1', kind: 'evidence', about: '그늘의 기온', summary: '재어 본 값', status: 'new', keywords: [], anchor_text: '', trigger_reason: '', created_at_ms: 0,
    sources: [{ title: '가로수와 기온', locator: 'https://a.example/1', quote: '그늘은 2.3도 낮았다' }],
  };
  window.__fake.install(async (cmd, args) => {
    if (cmd === 'beside_view') {
      const at = t.doc.indexOf(HERE);
      return {
        on: t.on, short: null, running: t.running, resting: t.resting,
        turns: t.turns.map((x) => ({ ...x, after: at < 0 ? null : [at, at + HERE.length], tail: HERE, placed: t.doc.includes(x.text) })),
      };
    }
    if (cmd === 'set_beside') return void ((t.on = args.on), (t.running = args.on && !t.turns.length));
    if (cmd === 'clear_beside') return void ((t.turns = []), (t.running = true));
    if (cmd === 'record_edits') {
      for (const e of args.edits) t.doc = t.doc.slice(0, e.pos) + e.inserted + t.doc.slice(e.pos + e.deleted.length);
      return { weight: 1, signals: 0, out_of_sync: false, now: args.idle ? now : null, cards: args.idle ? [card] : null, review: null };
    }
    if (cmd === 'open_doc') return (t.doc = TEXT), opened(args, { text: TEXT, cards: [card] });
    if (cmd === 'set_review') return { on: false, claims: [], waiting: 0 };
    return null;
  });
}

(async () => {
  const { browser, page } = await start();
  page.setDefaultTimeout(9000);
  await page.addInitScript(fake, { TEXT, HERE });
  await page.goto('/');
  const path = '/서재/글/첫 글/본문.txt';
  const calls = (cmd) => page.evaluate((cmd) => window.__calls.filter((c) => c.cmd === cmd).map((c) => c.args), cmd);
  const doc = () => page.evaluate(() => window.yeobaek.view.state.doc.toString());
  const status = () => page.textContent('#beside-status');
  const live = (text, at = path) => page.evaluate(([p, t]) => window.__emit('beside_live', { path: p, text: t }), [at, text]);
  /** 앱이 한 문단을 다 썼다 */
  const finish = (turn, error = null) => page.evaluate(([p, turn, error]) => {
    window.__t.running = false;
    if (turn) window.__t.turns.push(turn);
    window.__emit('beside', { added: turn ? 1 : 0, dropped: [], error, path: p, hold: null });
  }, [path, turn, error]);
  const seen = (s) => page.$eval(s, (e) => { const c = getComputedStyle(e); return c.visibility === 'visible' && e.getClientRects().length > 0; });
  const top = (s) => page.$eval(s, (e) => Math.round(e.getBoundingClientRect().top));
  await page.evaluate((p) => window.yeobaek.openPath(p), path);
  await page.waitForFunction(() => /^자료 1/.test(document.querySelector('#strip-count').textContent));

  // 켜기 전에는 없고 부르지도 않는다
  assert.strictEqual(await page.isVisible('#beside'), false);
  assert.deepStrictEqual(await calls('set_beside'), []);
  await page.click('#show-beside');
  await page.waitForFunction(() => /쓰는 중/.test(document.querySelector('#beside-status').textContent));
  assert.deepStrictEqual(await calls('set_beside'), [{ on: true }]);
  const below = await top('#show-panel');

  // 내가 쓰는 동안 AI의 글이 온 대로 보이고, 추천 글은 그 자리를 비킨다. 재료 번호는 보이지 않는다
  await page.click('.cm-content');
  await page.keyboard.press('Control+End');
  await page.keyboard.type(' 저녁이면');
  await live('담장 밑은');
  assert.strictEqual(await page.textContent('.beside-live'), '담장 밑은');
  await page.keyboard.type(' 평상도');
  await live('담장 밑은 한낮에도 서늘했다. 그늘은 볕보다 2.3도 낮았다[4');
  assert.strictEqual(await page.textContent('.beside-live'), '담장 밑은 한낮에도 서늘했다. 그늘은 볕보다 2.3도 낮았다');
  assert.strictEqual(await seen('#beside-text'), true);
  assert.strictEqual(await page.isVisible('#suggest-panel'), false);
  const type = (s) => page.$eval(s, (e) => { const c = getComputedStyle(e); return [c.fontFamily, c.fontSize]; });
  assert.deepStrictEqual(await type('.beside-live'), await type('.cm-line'), '두 글의 글씨가 같다');
  assert.ok(await page.evaluate(() => window.yeobaek.view.hasFocus), '쓰던 초점을 뺏지 않는다');
  if (process.argv[2]) await page.screenshot({ path: process.argv[2] });
  await live('다른 글의 것', '/서재/글/딴 글/본문.txt');
  assert.ok(!(await page.textContent('#beside')).includes('다른 글의 것'));

  // 다 쓰면 확인한 글로 바뀐다. 멈추지 않아도 바뀐다. 본문은 그대로다
  await page.keyboard.type(' 사라졌다.');
  await finish({ make: 100, text: MINE });
  await page.waitForSelector('.beside-turn');
  assert.strictEqual(await page.$('.beside-live'), null);
  assert.strictEqual(await page.textContent('.beside-sources'), '[1] 가로수와 기온, https://a.example/1');
  assert.strictEqual(await doc(), `${TEXT} 저녁이면 평상도 사라졌다.`);

  // 넣으면 AI가 쓴 글로 그 문단 뒤에 한 번만 들어가고, ⌘Z로 빠진다
  await page.mouse.move(700, 300);
  await page.mouse.move(900, 320);
  await page.evaluate(() => { const b = document.querySelector('.beside-turn button'); b.click(); b.click(); });
  await page.waitForSelector('.beside-placed');
  assert.strictEqual((await doc()).split('담장 밑은').length, 2);
  const put = (await calls('record_edits')).flatMap((c) => c.edits).filter((e) => e.make);
  assert.deepStrictEqual(put.map((e) => [e.via, e.make, e.inserted.trim()]), [['ai_write', 100, MINE]]);
  await page.keyboard.press('Control+z');
  assert.strictEqual(await doc(), `${TEXT} 저녁이면 평상도 사라졌다.`);

  // 글이 길어져도 아래의 자료는 그 자리다. 끝을 보고 있으면 따라가고, 위를 읽고 있으면 두어 둔다
  const long = '골목 끝까지 볕이 들었다. '.repeat(40);
  for (const make of [101, 102, 103]) await finish({ make, text: `${make} ${long}` });
  await page.waitForFunction(() => document.querySelectorAll('.beside-turn').length === 4);
  assert.strictEqual(await top('#show-panel'), below);
  const gap = () => page.$eval('#beside-text', (b) => b.scrollHeight - b.scrollTop - b.clientHeight);
  assert.ok(await gap() < 2, '끝을 따라간다');
  await page.$eval('#beside-text', (b) => { b.scrollTop = 0; });
  await finish({ make: 104, text: `104 ${long}` });
  await page.waitForFunction(() => document.querySelectorAll('.beside-turn').length === 5);
  assert.strictEqual(await page.$eval('#beside-text', (b) => b.scrollTop), 0);

  // 실패는 이 칸에만 알린다. 한도에 닿으면 까닭을 보인다
  await finish(null, '같이 쓰기: 연결 실패');
  await page.waitForFunction(() => /쓰지 못했습니다\(연결 실패\)/.test(document.querySelector('#beside-status').textContent));
  await page.evaluate(() => { window.__t.resting = '오늘 자동으로 쓸 양을 다 썼습니다. 내일 다시 이어 씁니다.'; });
  await finish(null);
  await page.waitForFunction(() => /내일 다시/.test(document.querySelector('#beside-status').textContent));
  await page.evaluate(() => { window.__t.resting = null; });

  // 새로 쓰기: 비우고 바로 다시 쓴다
  await page.click('#beside-clear');
  await page.waitForFunction(() => !document.querySelector('.beside-turn'));
  assert.match(await status(), /쓰는 중/);
  assert.strictEqual((await calls('clear_beside')).length, 1);

  // 자료를 펴면 칸이 낮아져도 끝을 보고 있던 것은 끝이 보인다
  for (const make of [201, 202, 203]) await finish({ make, text: `${make} ${long}` });
  await page.waitForFunction(() => document.querySelectorAll('.beside-turn').length === 3);
  await page.$eval('#beside-text', (b) => { b.scrollTop = b.scrollHeight; });
  await page.waitForTimeout(50);
  await side(page, 'panel');
  await page.waitForTimeout(50);
  assert.ok(await gap() < 2, '자료를 펴도 끝이 보인다');

  // 다른 탭을 보는 동안에는 쉬고, 돌아오면 잇는다
  await side(page, 'talk');
  await page.waitForFunction(() => window.__calls.filter((c) => c.cmd === 'set_beside').at(-1).args.on === false);
  await side(page, 'along');
  await page.waitForFunction(() => window.__calls.filter((c) => c.cmd === 'set_beside').at(-1).args.on === true);

  // 다시 열어도 켜져 있고, 끄면 추천 글이 돌아온다
  await page.reload();
  await page.evaluate((p) => window.yeobaek.openPath(p), path);
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === 'set_beside'));
  assert.deepStrictEqual(await calls('set_beside'), [{ on: true }]);
  assert.strictEqual(await page.isVisible('#beside'), true);
  await page.click('#show-beside');
  assert.deepStrictEqual([await page.isVisible('#beside'), await page.isVisible('#suggest-panel')], [false, true]);
  await page.waitForFunction(() => window.__calls.filter((c) => c.cmd === 'set_beside').at(-1).args.on === false);

  await browser.close();
  console.log('beside ok');
})().catch((e) => { console.error(e); process.exit(1); });
