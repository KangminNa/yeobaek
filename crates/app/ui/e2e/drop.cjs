// 끌어다 놓기 시험(11-3): 원문 구절이 있는 카드만 끌 수 있다. 숫자가 있는 카드를 문단에 놓으면 종류 칸(표·도표·인용)이 뜨고,
// 고르면 그 문단 뒤에 블록 자리 줄이 들어가고 card_block이 채운다. 숫자가 없는 카드는 바로 인용이 된다.
// Esc는 아무것도 만들지 않는다. 끌지 않고 "본문에 넣기"로도 된다(커서가 있는 문단 뒤). 카드 글은 HTML이 아니다.
// Tauri 백엔드는 가짜다. 실행: ui에서 `npm run dev`를 띄운 뒤 `node e2e/drop.cjs [스크린샷 경로]`.
const { chromium } = require('playwright');
const assert = require('assert');

const DOC = '첫 문단이다.\n\n둘째 문단이다.\n\n셋째 문단.';
const NUMBERS = '가 도시는 2.1도, 나 도시는 1.4도 낮았다.';
const WORDS = '나무 그늘은 <b>걷는</b> 사람을 쉬게 한다.';

(async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  page.on('pageerror', (e) => console.log('PAGE ERROR', e.message));
  await page.addInitScript(({ DOC, NUMBERS, WORDS }) => {
    window.__calls = [];
    const cbs = {};
    let id = 0;
    let nextBlock = 1;
    const now = { focus: [], hesitations: [], purpose: { has_topic: false, covered: [], missing: [], avoided: [] }, today: { typed: 0, doc_chars: 3 }, next: { weight: 0, threshold: 5, waiting_on: ['weight'] } };
    const card = (id, about, quote) => ({
      id, kind: 'evidence', about, summary: '요약', keywords: [], anchor_text: '', status: 'new', trigger_reason: '{}', created_at_ms: 1,
      sources: [{ title: '도시 기온 조사', locator: 'https://example.org/heat', quote }],
    });
    const cards = [card('c1', '도시 기온', NUMBERS), card('c2', '그늘 <img src=x onerror="window.__xss=1">', WORDS), card('c3', '구절 없음', null)];
    const src = [{ title: '도시 기온 조사', locator: 'https://example.org/heat' }];
    const views = {};
    window.__fail = false;
    window.__TAURI_INTERNALS__ = {
      transformCallback: (cb) => ((cbs[++id] = cb), id),
      invoke: async (cmd, args) => {
        window.__calls.push({ cmd, args: JSON.parse(JSON.stringify(args ?? {})) });
        if (cmd === 'initial_path') return null;
        if (cmd === 'plugin:event|listen') return 1;
        if (cmd === 'open_doc')
          return { review: { on: false, claims: [], waiting: 0 }, predictions: { open: [], hits: 0, missed: 0, recent: [] }, blocks: [], path: args.path, text: DOC, now, cards, chat: { turns: [], previous: null, context: [] }, purpose: { kind: 'paper', fields: [], version: 0, layouts: { paper: [], essay: [] } } };
        if (cmd === 'new_block') {
          const n = nextBlock++;
          views[n] = { id: n, kind: args.kind, caption: '', version: 0, data: null, versions: [], declined: null, dropped: 0 };
          return n;
        }
        if (cmd === 'block_view') return views[args.id];
        if (cmd === 'card_block') {
          await new Promise((r) => setTimeout(r, 200));
          if (window.__fail) throw '이 카드의 원문 구절에는 숫자가 없어 표나 도표로 만들 수 없습니다';
          const v = views[args.id];
          const data = v.kind === 'quote'
            ? { kind: 'quote', title: '', columns: [], rows: [], row_sources: [], sources: src, chart: null, quote: { text: args.card === 'c2' ? WORDS : NUMBERS, source: 1 } }
            : { kind: v.kind, title: '', columns: ['도시', '낮아진 기온(도)'], rows: [['가', '2.1'], ['나', '1.4']], row_sources: [1, 1], sources: src, chart: v.kind === 'chart' ? { type: 'bar', x: 0, y: [1], log: false } : null, quote: null };
          views[args.id] = { ...v, version: 1, data, versions: [{ version: 1, at: 1, model: v.kind === 'quote' ? '여백/카드 그대로' : 'mock/m', request: '카드' }] };
          return views[args.id];
        }
        if (cmd === 'reading_view') return null;
        if (cmd === 'record_edits') return { weight: 1, signals: 0, out_of_sync: false, now: null, cards: null, review: null };
        if (cmd === 'set_review') return { on: false, claims: [], waiting: 0 };
        return null;
      },
    };
  }, { DOC, NUMBERS, WORDS });

  await page.goto('http://localhost:1420');
  const calls = (cmd) => page.evaluate((cmd) => window.__calls.filter((c) => c.cmd === cmd), cmd);
  const doc = () => page.evaluate(() => window.yeobaek.view.state.doc.toString());
  await page.evaluate(() => window.yeobaek.openPath('/서재/글/첫 글/본문.txt'));
  await page.waitForSelector('.card');

  // 1) 원문 구절이 있는 카드만 끌 수 있다. 카드 글은 글자로만
  const cards = await page.$$eval('.card', (ls) => ls.map((l) => [l.getAttribute('draggable'), l.dataset.numbers ?? null, !!l.querySelector('.card-insert')]));
  assert.deepStrictEqual(cards, [['true', 'true', true], ['true', 'false', true], [null, null, false]]);
  assert.strictEqual(await page.$('.card img'), null);

  // 2-0) 끄는 동안: 놓일 줄 아래에 가로줄. 카드가 아닌 것을 끌면 보이지 않는다
  const over = (mime) =>
    page.evaluate((mime) => {
      const line = document.querySelectorAll('.cm-content .cm-line')[2];
      const r = line.getBoundingClientRect();
      const dt = new DataTransfer();
      dt.setData(mime, '{"id":"c1","numbers":true}');
      line.dispatchEvent(new DragEvent('dragover', { dataTransfer: dt, clientX: r.left + 5, clientY: r.top + 5, bubbles: true, cancelable: true }));
      const bar = document.querySelector('.drop-line');
      if (!bar) return null;
      const top = bar.getBoundingClientRect().top;
      return top > (r.top + r.bottom) / 2 && top <= r.bottom + 4;
    }, mime);
  assert.strictEqual(await over('text/plain'), null);
  assert.strictEqual(await over('application/x-yeobaek-card'), true, '둘째 문단 줄의 아래쪽');
  await page.evaluate(() => document.querySelector('.cm-content').dispatchEvent(new DragEvent('dragend', { bubbles: true })));
  assert.strictEqual(await page.$('.drop-line'), null);

  // 2) 숫자 있는 카드를 첫 문단에 놓으면: 종류 칸. 표를 고르면 첫 문단 뒤에 자리 줄
  const line = (n) => `.cm-content .cm-line >> nth=${n}`;
  await page.dragAndDrop('.card[data-card="c1"]', line(0));
  await page.waitForSelector('.drop-menu');
  assert.deepStrictEqual(await page.$$eval('.drop-menu button', (bs) => bs.map((b) => b.textContent)), ['표', '도표', '인용']);
  assert.strictEqual(await page.evaluate(() => document.activeElement.textContent), '표', '첫 칸에 초점');
  assert.strictEqual(await page.$('.drop-line'), null, '놓으면 가로줄은 사라진다');
  if (process.argv[2]) await page.screenshot({ path: process.argv[2] });
  await page.click('.drop-menu button[data-kind="table"]');
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === 'card_block'));
  assert.deepStrictEqual((await calls('new_block')).map((c) => c.args), [{ kind: 'table' }]);
  assert.deepStrictEqual((await calls('card_block'))[0].args, { id: 1, card: 'c1' });
  assert.strictEqual(await doc(), '첫 문단이다.\n[[블록 1]]\n\n둘째 문단이다.\n\n셋째 문단.');
  await page.waitForSelector('.cm-block table');
  assert.match(await page.textContent('.cm-block'), /2\.1/);
  assert.strictEqual(await page.$('.drop-menu'), null);

  // 3) 숫자 없는 카드는 묻지 않고 인용. 셋째 문단 뒤에
  await page.dragAndDrop('.card[data-card="c2"]', line(4));
  await page.waitForFunction(() => window.__calls.filter((c) => c.cmd === 'card_block').length === 2);
  assert.strictEqual(await page.$('.drop-menu'), null);
  assert.deepStrictEqual((await calls('new_block')).at(-1).args, { kind: 'quote' });
  assert.ok((await doc()).endsWith('셋째 문단.\n[[블록 2]]\n'), await doc());
  await page.waitForFunction(() => document.querySelectorAll('.cm-block').length === 2 && /나무 그늘은 <b>걷는<\/b>/.test(document.querySelectorAll('.cm-block')[1].textContent));
  assert.strictEqual(await page.$('.cm-block b'), null, '인용 글은 HTML이 아니다');
  assert.strictEqual(await page.evaluate(() => window.__xss), undefined);

  // 4) Esc: 아무것도 만들지 않는다
  await page.dragAndDrop('.card[data-card="c1"]', line(2));
  await page.waitForSelector('.drop-menu');
  await page.keyboard.press('Escape');
  assert.strictEqual(await page.$('.drop-menu'), null);
  assert.strictEqual((await calls('new_block')).length, 2);

  // 5) 끌지 않고: 커서가 있는 문단(둘째) 뒤에 도표
  await page.click(line(2));
  await page.click('.card[data-card="c1"] .card-insert');
  await page.waitForSelector('.drop-menu');
  await page.click('.drop-menu button[data-kind="chart"]');
  await page.waitForFunction(() => window.__calls.filter((c) => c.cmd === 'card_block').length === 3);
  assert.deepStrictEqual((await calls('new_block')).at(-1).args, { kind: 'chart' });
  assert.match(await doc(), /둘째 문단이다\.\n\[\[블록 3\]\]\n/);
  await page.waitForFunction(() => !!document.querySelector('.cm-block svg'));

  // 6) 실패하면 그 블록에 까닭을 보인다
  await page.evaluate(() => {
    window.__fail = true;
  });
  await page.click(line(0));
  await page.click('.card[data-card="c1"] .card-insert');
  await page.click('.drop-menu button[data-kind="table"]');
  await page.waitForFunction(() => /숫자가 없어/.test(document.querySelector('.editor').textContent));

  await browser.close();
  console.log('ALL OK');
})().catch((e) => {
  console.error(e);
  process.exit(1);
});
