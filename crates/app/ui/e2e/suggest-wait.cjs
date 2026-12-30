// 추천을 기다리는 동안의 시험: 첫 추천은 이 칸을 보며 기다려도, 마지막 글자가 조합 중이어도 보인다.
// 보던 추천은 새것이 와도 두고, 새것이 온 뒤에 글을 더 쓰고 멈췄거나 보던 것을 다 넣고 치웠을 때 바꾼다.
// 적던 말과 조합은 끊기지 않는다. 누르는 순간에 다시 그리지 않는다. 기다리는 것은 그 글의 칸에만 보인다.
// Tauri 백엔드는 가짜다. 실행: ui에서 `npm run dev`를 띄운 뒤 `node e2e/suggest-wait.cjs [시험 이름의 일부]`.
const assert = require('assert');
const { openSuggest, TEXT, HERE, SHADE } = require('./lib/suggest.cjs');

const FIRST = ['그늘과 기온 차이', '전화를 끊은 뒤', '평상의 이웃들'];
const SHORT = '목적을 적거나 100자 넘게 쓰면 추천할 수 있습니다.';

/** 시험 하나. 저마다 새 창에서 한꺼번에 돈다 */
const cases = {
  async '보던 것을 두고, 새것이 온 뒤에 더 쓰고 멈추면 바꾼다'({ page, whats, of, expand, write, arrive, drawn, kept, focus }) {
    // 첫 추천은 이 칸을 보며 기다려도 온다. 지킬 추천이 없다
    await write(' 더 쓴 글.');
    await page.evaluate(() => { window.__t.running = true; });
    await page.waitForFunction(() => /쓰고 있습니다/.test(document.querySelector('#suggest-status').textContent), null, { timeout: 8000 });
    await page.hover('#suggest-status');
    await arrive('첫 추천');
    await drawn('첫 추천');
    // 글쇠로 와서 읽는 동안에도, 본문으로 돌아가도 그대로다
    await page.keyboard.press('Control+2');
    assert.deepStrictEqual(await focus(), ['suggest-panel', 'insert']);
    await arrive('둘째 추천');
    await kept('첫 추천');
    assert.deepStrictEqual(await focus(), ['suggest-panel', 'insert']);
    await page.keyboard.press('Escape');
    await page.hover('.cm-content');
    await page.waitForTimeout(1200);
    await kept('첫 추천');
    // 더 쓰고 멈춰도 마우스로 이 칸을 짚고 있으면 둔다. 다시 쓰고 멈추면 바꾼다
    await page.keyboard.type('가');
    await page.hover('#suggest .suggest-text');
    await page.waitForTimeout(5300);
    await kept('첫 추천');
    await page.keyboard.type('나');
    await drawn('둘째 추천', 8000);
    assert.strictEqual(await page.isVisible('#suggest-new'), false);
    // 보던 것을 다 치웠으면 온 것을 바로 그린다. 치운 것은 글을 더 쓸 때까지 지난 추천에서 되돌릴 수 있다
    await page.click(of(0, '[data-act="off"]'));
    await page.waitForSelector(of(0, '[data-act="back"]'));
    await arrive('셋째 추천');
    await drawn('셋째 추천');
    await page.click('#suggest-past > summary');
    await page.click('#suggest-past [data-act="back"]');
    await page.waitForFunction(() => /둘째 추천/.test(document.querySelector('#suggest-past .suggest-what')?.textContent));
    assert.deepStrictEqual(await whats(), ['셋째 추천']);
    // 새 추천 보기를 누르면 초점은 그 제목으로
    await arrive('넷째 추천');
    await kept('셋째 추천');
    await page.click('#suggest-new');
    await drawn('넷째 추천');
    assert.strictEqual(await page.evaluate(() => document.activeElement.textContent), '넷째 추천');
    await expand(0);
  },

  async '이 칸에 와 있어도, 목적을 적어도 추천받기가 풀린다'({ page, write, free }) {
    await write(' 새로 쓴 글이다.');
    await page.evaluate(() => { window.__t.short = null; });
    await page.hover('#suggest-go');
    await free();
    await page.evaluate((short) => {
      window.__t.short = short;
      const { invoke } = window.__TAURI_INTERNALS__;
      const purpose = { kind: 'essay', fields: [], version: 0, layouts: { paper: [], essay: ['하고 싶은 말'] } };
      window.__TAURI_INTERNALS__.invoke = async (cmd, args) => {
        if (cmd === 'save_purpose') window.__t.short = null;
        if (cmd === 'save_purpose') return { purpose, status: { now: null } };
        const out = await invoke(cmd, args);
        return cmd === 'open_doc' ? { ...out, purpose } : out;
      };
    }, SHORT);
    page.on('dialog', (d) => d.accept()); // 저장하지 않은 내용
    await page.evaluate(() => window.yeobaek.openPath('/서재/글/첫 글/본문.txt'));
    await page.waitForFunction(() => document.querySelector('#suggest-go').ariaDisabled === 'true');
    await page.click('#purpose-section summary');
    await page.click('#purpose-edit');
    await page.fill('#purpose textarea', '나무는 시설이다');
    await page.click('#purpose button[type=submit]');
    await free();
  },

  async '마지막 글자가 조합 중인 채로 멈춰도 누른 추천이 온다'({ page, of, write, compose, drawn }) {
    await page.evaluate(() => { window.__t.ms = 1500; });
    await page.click('#suggest-go');
    await write(' 비가 왔');
    await compose();
    await drawn(FIRST[0], 9000);
    assert.ok(await page.evaluate(() => window.yeobaek.view.composing), '조합은 이어진다');
    // 그대로 넣어도 조합하던 글자가 남고 그 문단 뒤에 들어간다
    await page.click(of(0, '.suggest-insert'));
    await page.waitForFunction((t) => window.yeobaek.view.state.doc.toString() === t, `${TEXT.replace(HERE, `${HERE}\n\n${SHADE}`)} 비가 왔다`);
  },

  async '고칠 말을 적는 동안 그 추천을 옮기거나 갈지 않는다'({ page, expand, status, of, receive, next, write, compose, drawn, kept, focus }) {
    const ask = of(0, '[data-act=ask]');
    await receive();
    await expand(0);
    await next('딴 추천');
    await page.evaluate(() => { window.__t.ms = 600; });
    await page.click('#suggest-go');
    await page.click(ask);
    await page.keyboard.type('할머니 이야기를 넣어서', { delay: 100 });
    assert.strictEqual(await page.inputValue(ask), '할머니 이야기를 넣어서');
    assert.match(await status(), /보던 것은 그대로 두었습니다/);
    await kept(...FIRST);
    assert.deepStrictEqual(await focus(), ['suggest-panel', 'ask']);
    // 이어 쓴 문단이 바뀌어도(자리의 글이 달라진다) 적던 칸은 그대로다. 조합도 이어진다
    await page.evaluate((s) => { document.querySelector(s).__same = true; }, ask);
    await page.click('.cm-content');
    await page.evaluate((h) => { const v = window.yeobaek.view; v.dispatch({ selection: { anchor: v.state.doc.toString().indexOf(h) + 3 } }); }, HERE);
    await page.keyboard.type('무');
    await page.click(ask);
    await page.keyboard.press('End');
    await compose();
    await page.waitForTimeout(4800);
    assert.strictEqual(await page.evaluate((s) => document.querySelector(s).__same, ask), true);
    assert.strictEqual(await page.inputValue(ask), '할머니 이야기를 넣어서다');
    // 본문으로 돌아가 더 쓰고 멈추면 바꾼다. 적던 말은 지난 추천에 남아 있다
    await write('끝.');
    await drawn('딴 추천', 8000);
    assert.strictEqual(await page.inputValue('#suggest-past [data-act=ask]'), '할머니 이야기를 넣어서다');
  },

  async '누르는 순간에 다시 그리지 않는다'({ page, whats, of, receive, next, write, drawn }) {
    await receive();
    await next('딴 추천');
    await page.evaluate(() => { window.__t.ms = 3000; });
    await page.click('#suggest-go');
    await write('');
    const at = await (await page.$(of(0, '.suggest-insert'))).boundingBox();
    await page.mouse.move(at.x + 20, at.y + 8);
    // 답이 쓰는 동안에 오게 한다
    do {
      await page.keyboard.type(' 쓴다.');
      await page.waitForTimeout(100);
    } while (await page.evaluate(() => window.__t.batches.length < 2));
    // 쓰는 동안 여백은 비어 있다. 마우스를 움직여야 단추가 보인다
    assert.strictEqual(await page.isVisible(of(0, '.suggest-insert')), false);
    await page.mouse.move(at.x + 22, at.y + 9);
    await page.mouse.down();
    await page.waitForTimeout(1300);
    assert.deepStrictEqual(await whats(), FIRST);
    await page.mouse.up();
    await page.waitForFunction((t) => window.yeobaek.view.state.doc.toString().includes(t), SHADE);
    await drawn('딴 추천');
  },

  async '기다리는 사이 다른 글을 열면 그 글의 칸은 바쁘지 않다'({ page, status, open, free }) {
    await page.evaluate(() => { window.__t.ms = 5000; });
    await page.click('#suggest-go');
    assert.match(await status(), /AI에 보냈습니다/);
    await open('/서재/글/둘째 글/본문.txt');
    await free();
    assert.strictEqual(await page.textContent('#suggest-go'), '추천받기');
  },

  async '본문에 넣기를 빠르게 두 번 눌러도 한 번만 들어간다'({ page, doc, of, receive }) {
    await receive();
    await page.evaluate(() => { window.__t.slow = 40; });
    for (const gap of [10, 30, 60]) {
      const { x, y } = await (await page.$(of(0, '.suggest-insert'))).boundingBox();
      await page.mouse.move(x + 20, y + 8);
      for (let i = 0; i < 2; i++) {
        await page.mouse.down();
        await page.waitForTimeout(80);
        await page.mouse.up();
        await page.waitForTimeout(gap);
      }
      await page.waitForFunction(() => /본문에 넣음/.test(document.querySelector('#suggest').textContent));
      await page.waitForTimeout(300);
      assert.strictEqual((await doc()).split(SHADE).length, 2, `${gap}ms`);
      await page.click('.cm-content');
      await page.keyboard.press('Control+z');
      await page.waitForSelector(of(0, '.suggest-insert'), { timeout: 8000 });
    }
  },

  async '보이던 자리가 없어졌으면 넣지 않고 자리를 다시 보인다'({ page, doc, of, receive }) {
    await receive();
    await page.evaluate((h) => { const v = window.yeobaek.view; v.focus(); v.dispatch({ selection: { anchor: v.state.doc.toString().indexOf(h) + 3 } }); }, HERE);
    await page.keyboard.type('무');
    await page.keyboard.press('Control+Home');
    const now = await doc();
    await page.click(of(0, '.suggest-insert'));
    await page.waitForFunction(() => /다시 눌러 주세요/.test(document.querySelector('#notice').textContent));
    assert.strictEqual(await doc(), now);
    assert.match(await page.textContent(of(0, '.suggest-tail')), /커서가 있는 문단 뒤에/);
    await page.click(of(0, '.suggest-insert'));
    await page.waitForFunction((t) => window.yeobaek.view.state.doc.toString().includes(t), SHADE);
  },

  async '제목을 눌러 읽는 중에 칸이 튀지 않는다'({ page, of, receive, expand }) {
    await page.setViewportSize({ width: 1440, height: 500 });
    await receive();
    await expand(1);
    // 그 추천이 이어지는 문단을 고친다: 자리의 글이 달라져 다시 그린다
    await page.evaluate(() => { const v = window.yeobaek.view; v.focus(); v.dispatch({ selection: { anchor: v.state.doc.toString().indexOf('전화를') } }); });
    await page.keyboard.type('또 ');
    await page.click(of(1, 'summary'));
    await page.click(of(1, 'summary'));
    await page.$eval(of(1, 'summary'), (e) => e.scrollIntoView());
    const at = () => page.evaluate(() => [document.querySelector('#side').scrollTop, document.activeElement.closest('.suggestion')?.dataset.key]);
    const was = await at();
    assert.ok(was[0] > 0 && was[1], JSON.stringify(was));
    await page.waitForTimeout(5200);
    assert.deepStrictEqual(await at(), was);
  },

  async '위의 추천을 고친 글이 와서 길이가 바뀌어도 읽던 추천은 제자리다'({ page, of, receive, expand }) {
    await page.setViewportSize({ width: 1440, height: 400 });
    await receive();
    await expand(1);
    await page.evaluate(() => { window.__t.ms = 1500; });
    await page.click(of(0, '[data-act="short"]'));
    await page.$eval(of(1, 'summary'), (e) => e.scrollIntoView());
    const at = () => page.evaluate((s) => [document.querySelector(s).getBoundingClientRect().top, document.querySelector('#suggest .suggestion').offsetHeight], of(1, 'summary'));
    const was = await at();
    await page.waitForFunction(() => /다시 쓴 글이다/.test(document.querySelector('#suggest .suggest-text')?.textContent));
    const now = await at();
    assert.notStrictEqual(now[1], was[1], '위 추천의 높이가 바뀌어야 시험이 된다');
    assert.ok(Math.abs(now[0] - was[0]) <= 1, `${was} → ${now}`);
  },

  async '고쳐 달라고 하고 이어 써도 고친 글을 본 뒤에 바꾼다'({ page, of, receive, arrive, write, drawn }) {
    await receive();
    await page.evaluate(() => { window.__t.ms = 2500; });
    await page.click(of(0, '[data-act="short"]'));
    await arrive('새로 온 추천');
    await write(' 이어 쓴다.');
    await page.waitForFunction(() => /다시 쓴 글이다/.test(document.querySelector('#suggest .suggest-text')?.textContent), null, { timeout: 9000 });
    await page.waitForTimeout(4500);
    assert.match(await page.textContent(of(0, '.suggest-text')), /다시 쓴 글이다/);
    await write(' 더 쓴다.');
    await drawn('새로 온 추천', 8000);
  },

  async '접힌 지난 추천 속의 펴 둔 추천에 걸리지 않고 ⌘2로 이 칸에 온다'({ page, of, receive, expand, next, drawn, focus }) {
    await receive();
    await expand(1);
    await next('딴 추천');
    await page.click('#suggest-go');
    await drawn('딴 추천');
    await page.click(of(0, '.suggest-insert'));
    await page.waitForFunction(() => /본문에 넣음/.test(document.querySelector('#suggest').textContent));
    await page.keyboard.press('Control+2');
    assert.strictEqual((await focus())[0], 'suggest-panel');
  },
};

async function run([name, test]) {
  const s = await openSuggest({}, /추천받기가 풀린다/.test(name) ? `window.__t.short = '${SHORT}'` : undefined);
  const { page, whats } = s;
  try {
    await test({
      ...s,
      /** 본문 끝에 이어 쓴다 */
      async write(text) {
        await page.click('.cm-content');
        await page.keyboard.press('Control+End');
        await page.keyboard.type(text);
      },
      /** 마지막 글자를 조합 중에 둔다 */
      async compose() {
        const cdp = await page.context().newCDPSession(page);
        for (const text of ['ㄷ', '다']) await cdp.send('Input.imeSetComposition', { text, selectionStart: 1, selectionEnd: 1 });
      },
      arrive: (what) => page.evaluate((what) => window.__t.arrive(what), what),
      /** 다음에 누르면 올 추천 */
      next: (what) => page.evaluate((what) => { window.__t.next = [{ versions: [window.__t.version('딴 글이다.', 400, { what })] }]; }, what),
      drawn: (what, timeout = 3000) => page.waitForFunction((w) => document.querySelector('#suggest .suggest-what')?.textContent === w, what, { timeout }),
      /** 새 추천이 와 있는데 보던 것이 그대로다 */
      async kept(...all) {
        await page.waitForSelector('#suggest-new:not([hidden])');
        assert.deepStrictEqual(await whats(), all);
      },
      free: () => page.waitForFunction(() => document.querySelector('#suggest-go').ariaDisabled === 'false', null, { timeout: 7000 }),
      focus: () => page.evaluate(() => [document.activeElement.closest('#editor, #suggest-panel')?.id, document.activeElement.dataset.act]),
    });
  } catch (e) {
    e.message = `${name}: ${e.message}`;
    throw e;
  } finally {
    await s.browser.close();
  }
}

(async () => {
  const all = await Promise.allSettled(Object.entries(cases).filter(([name]) => name.includes(process.argv[2] ?? '')).map(run));
  const bad = all.filter((r) => r.status === 'rejected');
  for (const r of bad) console.error(r.reason);
  if (bad.length) process.exit(1);
  console.log('ALL OK');
})();
