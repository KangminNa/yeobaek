// 글만 읽으면(11-2) 시험: 글을 열면 패널에 칸이 생기고, 짧으면 버튼이 잠긴다. 누르면 read_draft를 부르고
// 목적 칸과 읽힌 것을 나란히, 목적 낱말 비교, 읽힌 주장(누르면 본문의 그 구절을 고른다)을 그린다.
// 모델 글이 본문을 되풀이했으면 사용자 문장(«», 본문 문장)으로, 찾지 못한 주장은 누를 수 없다. 글은 HTML이 아니다.
// 읽힌 뒤 글이 바뀌면(멈출 때 reading_view) 알린다. 실패하면 알림을 띄우고 버튼을 되살린다.
// Tauri 백엔드는 가짜다. 실행: ui에서 `npm run dev`를 띄운 뒤 `node e2e/reading.cjs [스크린샷 경로]`.
const { chromium } = require('playwright');
const assert = require('assert');

const TEXT = '긴 문맥을 받는 언어 모델은 앞부분 정보를 덜 쓴다. 이 글은 원인이 위치 인코딩에 있다고 본다.\n\n실험에서 위치 인코딩을 바꾸면 정확도가 올랐다.';
const QUOTE = '원인이 위치 인코딩에 있다고';

(async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  page.on('pageerror', (e) => console.log('PAGE ERROR', e.message));
  await page.addInitScript(({ TEXT, QUOTE }) => {
    window.__calls = [];
    const cbs = {};
    let id = 0;
    const now = { focus: [], hesitations: [], purpose: { has_topic: false, covered: [], missing: [], avoided: [] }, today: { typed: 0, doc_chars: 3 }, next: { weight: 0, threshold: 5, waiting_on: ['weight'] } };
    const rows = (read) => [
      { field: '누가 읽나', purpose: '심사위원', read: read ? { text: '이 주제를 처음 접하는 독자 <img src=x onerror="window.__xss=1">', own: false } : null },
      { field: '읽고 나서 무엇을', purpose: null, read: read ? { text: '원인을 알게 된다.', own: false } : null },
      { field: '한 문장으로', purpose: '앞부분 손실은 위치 인코딩 때문이다', read: read ? { text: '긴 문맥을 받는 언어 모델은 앞부분 정보를 덜 쓴다.', own: true } : null },
    ];
    const at = TEXT.indexOf(QUOTE);
    window.__state = { chars: 120, done: null, stale: false, fail: false };
    window.__view = () => {
      const s = window.__state;
      return {
        done: s.done,
        rows: rows(!!s.done),
        claims: s.done
          ? [
              { said: { text: '위치 인코딩이 원인이다', own: false }, quote: QUOTE, range: [at, at + QUOTE.length] },
              { said: { text: '사라진 주장', own: false }, quote: '없어진 구절', range: null },
            ]
          : [],
        unquoted: s.done ? 1 : 0,
        fit: s.done ? { has_topic: true, covered: ['위치', '인코딩'], missing: ['손실'], avoided: ['학습'] } : { has_topic: true, covered: [], missing: [], avoided: [] },
        stale: s.stale,
        chars: s.chars,
        min_chars: 200,
      };
    };
    window.__TAURI_INTERNALS__ = {
      transformCallback: (cb) => ((cbs[++id] = cb), id),
      invoke: async (cmd, args) => {
        window.__calls.push({ cmd, args: JSON.parse(JSON.stringify(args ?? {})) });
        if (cmd === 'initial_path') return null;
        if (cmd === 'plugin:event|listen') return 1;
        if (cmd === 'reading_view') return window.__view();
        if (cmd === 'read_draft') {
          await new Promise((r) => setTimeout(r, 300));
          if (window.__state.fail) throw '두뇌를 쓸 수 없습니다: 연결 실패';
          window.__state.done = { at: Date.UTC(2026, 11, 23, 3, 4), brain: 'mock', model: 'echo' };
          window.__state.stale = false;
          return window.__view();
        }
        if (cmd === 'open_doc')
          return { path: args.path, text: TEXT, now, cards: [], chat: { turns: [], previous: null, context: [] }, purpose: { kind: 'paper', fields: [], version: 0, layouts: { paper: [], essay: [] } }, review: { on: false, claims: [], waiting: 0 }, predictions: { open: [], hits: 0, missed: 0, recent: [] }, blocks: [] };
        if (cmd === 'record_edits') return { weight: 1, signals: 0, out_of_sync: false, now: args.idle ? now : null, cards: null, review: null };
        if (cmd === 'set_review') return { on: false, claims: [], waiting: 0 };
        return null;
      },
    };
  }, { TEXT, QUOTE });

  await page.goto('http://localhost:1420');
  const calls = (cmd) => page.evaluate((cmd) => window.__calls.filter((c) => c.cmd === cmd), cmd);
  assert.strictEqual(await page.isHidden('#reading-section'), true, '글을 열기 전에는 칸이 없다');
  await page.evaluate(() => window.yeobaek.openPath('/서재/글/첫 글/본문.txt'));

  // 1) 짧은 글: 칸은 있고 버튼은 잠겨 있다
  await page.waitForSelector('#reading-section:not([hidden])');
  assert.strictEqual(await page.isDisabled('#reading-go'), true);
  assert.match(await page.textContent('#reading'), /200자 넘게 쓰면.*지금 120자/);

  // 2) 길어지면 열린다. 누르면 읽는 동안 잠그고, 무엇을 보내는지 알린다
  await page.evaluate(() => {
    window.__state.chars = 640;
  });
  await page.click('.cm-content');
  await page.keyboard.press('Control+End');
  await page.keyboard.type('x');
  await page.waitForFunction(() => !document.querySelector('#reading-go').disabled, null, { timeout: 8000 });
  assert.strictEqual(await page.textContent('#reading .small'), '');
  await page.click('#reading-go');
  assert.strictEqual(await page.textContent('#reading-go'), '읽는 중…');
  assert.strictEqual(await page.isDisabled('#reading-go'), true);
  assert.match(await page.textContent('#reading-status'), /목적, 제목, 대화, 모은 자료는 보내지 않습니다/);
  await page.waitForSelector('.read-row');
  assert.strictEqual((await calls('read_draft')).length, 1);
  assert.strictEqual(await page.textContent('#reading-go'), '다시 읽혀 보기');
  assert.match(await page.textContent('#reading-status'), /^echo · /);

  // 3) 목적과 나란히: 빈 목적 칸은 "비어 있음", 되풀이는 사용자 문장으로
  const rows = await page.$$eval('.read-row', (rs) =>
    rs.map((r) => [r.querySelector('.read-field').textContent, r.querySelector('.read-purpose').textContent, r.querySelector('.read-model').textContent]),
  );
  assert.deepStrictEqual(rows[1], ['읽고 나서 무엇을', '비어 있음', '원인을 알게 된다.']);
  assert.deepStrictEqual(rows[2], ['한 문장으로', '앞부분 손실은 위치 인코딩 때문이다', '«긴 문맥을 받는 언어 모델은 앞부분 정보를 덜 쓴다.» 본문 문장']);
  assert.match(rows[0][2], /<img src=x/, '모델 글은 글자로만');
  assert.strictEqual(await page.evaluate(() => window.__xss), undefined);
  assert.strictEqual(await page.$('#reading img'), null);
  const fit = await page.textContent('.read-fit');
  assert.match(fit, /목적 낱말 중 읽힌 것 2\/3/);
  assert.match(fit, /안 읽힘 손실/);
  assert.match(fit, /다루지 않기로 한 것이 읽힘 학습/);
  assert.match(await page.textContent('#reading'), /본문에 없는 구절을 단 주장 1개는 버렸습니다/);

  // 4) 주장을 누르면 본문의 그 구절을 고른다. 찾지 못한 주장은 누를 수 없다
  assert.strictEqual(await page.$$eval('.read-claims li', (ls) => ls.length), 2);
  assert.strictEqual(await page.$('.read-claims li.gone button'), null);
  assert.match(await page.textContent('.read-claims li.gone'), /지금 본문에서 찾지 못함/);
  await page.click('.read-claim');
  const sel = await page.evaluate(() => {
    const r = window.yeobaek.view.state.selection.main;
    return window.yeobaek.view.state.sliceDoc(r.from, r.to);
  });
  assert.strictEqual(sel, QUOTE);
  if (process.argv[2]) await page.locator('#reading-section').screenshot({ path: process.argv[2] });

  // 5) 그 뒤로 글이 바뀌면 멈출 때 알린다
  await page.evaluate(() => {
    window.__state.stale = true;
  });
  await page.click('.cm-content');
  await page.keyboard.type('더');
  await page.waitForFunction(() => /그 뒤로 글이 바뀌었습니다/.test(document.querySelector('#reading-status').textContent), null, { timeout: 8000 });

  // 6) 실패: 알리고 버튼을 되살린다. 지난 읽기는 그대로
  await page.evaluate(() => {
    window.__state.fail = true;
  });
  await page.click('#reading-go');
  await page.waitForFunction(() => document.querySelector('#reading-go').textContent === '다시 읽혀 보기');
  assert.strictEqual(await page.isDisabled('#reading-go'), false);
  assert.match(await page.textContent('body'), /읽히지 못했습니다: 두뇌를 쓸 수 없습니다/);
  assert.strictEqual(await page.$$eval('.read-row', (rs) => rs.length), 3);

  await browser.close();
  console.log('ALL OK');
})().catch((e) => {
  console.error(e);
  process.exit(1);
});
