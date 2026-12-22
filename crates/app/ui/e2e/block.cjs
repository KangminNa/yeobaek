// 블록 시험: 본문의 자리 줄(`[[블록 1]]`)이 블록(도표 SVG, 표, 인용)으로 그려지고 본문 글은 그대로다.
// 블록을 누르면 패널 "블록"에 버전이 보이고, 이전 버전을 누르면 그 버전으로 돌아간다. 캡션은 사용자가 쓴다.
// 쓰는 칸에서 `/표 …`를 보내면 그 자리에 자리 줄이 들어가고(block 편집), 만드는 동안 계속 쓸 수 있으며, 답이 오면 채워진다.
// 근거가 모자라 만들지 않으면 그 까닭을 보인다. 블록 글은 HTML이 아니다.
// 10-6: 블록마다 모델을 골라 같은 요청을 다른 모델로 만들어 나란히 보고 고른다(지금 버전은 고를 때까지 그대로).
// `/사진 …`은 그림 블록을 만들고, 그림 아래에 늘 "AI가 만든 그림 · 모델"이 붙는다. 그림은 PNG·JPEG·WebP data 주소만 그린다.
// Tauri 백엔드는 가짜다. 실행: ui에서 `npm run dev`를 띄운 뒤 `node e2e/block.cjs [스크린샷 경로]`.
const { chromium } = require('playwright');
const assert = require('assert');

const DOC = '서론. 처음 75.8%, 가운데 53.8%.\n\n[[블록 1]]\n\n끝.';

(async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  page.on('pageerror', (e) => console.log('PAGE ERROR', e.message));
  await page.addInitScript((doc) => {
    window.__calls = [];
    window.__release = [];
    const cbs = {};
    let id = 0;
    const now = { focus: [], hesitations: [], purpose: { has_topic: false, covered: [], missing: [], avoided: [] }, today: { typed: 0, doc_chars: 3 }, next: { weight: 0, threshold: 5, waiting_on: ['weight'] } };
    const src = [{ title: '자료 <b>굵게</b>', locator: 'https://example.org/a' }];
    const chart = (type) => ({
      kind: 'chart', title: '위치별 정확도 <img src=x onerror="window.__xss=1">',
      columns: ['위치', '정확도(%)'], rows: [['처음', '75.8'], ['가운데', '53.8']], row_sources: [1, 1], sources: src,
      chart: { type, x: 0, y: [1], log: false }, quote: null,
    });
    const versions = [
      { version: 1, at: 1, model: 'mock/m', request: '위치별 정확도를 막대로' },
      { version: 2, at: 2, model: 'mock/m', request: '선으로' },
    ];
    window.__b1 = { id: 1, kind: 'chart', caption: '', version: 2, data: chart('line'), versions, declined: null, dropped: 0 };
    const table = {
      kind: 'table', title: '정확도 표', columns: ['위치', '정확도(%)'], rows: [['처음', '75.8'], ['가운데', '53.8']],
      row_sources: [1, 1], sources: [{ title: '본문', locator: '본문' }], chart: null, quote: null,
    };
    window.__tableView = { id: 2, kind: 'table', caption: '', version: 1, data: table, versions: [{ version: 1, at: 3, model: 'mock/m', request: '위치별 정확도' }], declined: null, dropped: 1 };
    const table2 = { ...table, title: '정확도 표(다른 모델)', rows: [['처음', '75.8']] };
    const PNG = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNgYGAAAAAEAAH2FzhVAAAAAElFTkSuQmCC';
    const photo = (image) => ({
      id: 3, kind: 'photo', caption: '', version: 1, declined: null, dropped: 0, candidate: null, image,
      versions: [{ version: 1, at: 5, model: 'openai/gpt-image-x', request: '안개 낀 숲길' }],
      data: { kind: 'photo', title: '안개 낀 숲길', columns: [], rows: [], row_sources: [], sources: [], chart: null, quote: null,
        image: { file: 'image.png', mime: 'image/png', model: 'openai/gpt-image-x', prompt: '안개 낀 숲길' } },
    });
    window.__TAURI_INTERNALS__ = {
      transformCallback: (cb) => ((cbs[++id] = cb), id),
      invoke: async (cmd, args) => {
        window.__calls.push({ cmd, args: JSON.parse(JSON.stringify(args ?? {})) });
        if (cmd === 'initial_path') return null;
        if (cmd === 'plugin:event|listen') return 1;
        if (cmd === 'open_doc')
          return { review: { on: false, claims: [], waiting: 0 }, predictions: { open: [], hits: 0, missed: 0, recent: [] }, blocks: [window.__b1], path: args.path, text: doc, now, cards: [], chat: { turns: [], previous: null, context: [] }, purpose: { kind: 'paper', fields: [], version: 0, layouts: { paper: [], essay: [] } } };
        if (cmd === 'write_context') return [{ key: 'near', label: '쓰는 곳 문단 1', fixed: false, ranges: [] }];
        if (cmd === 'model_choices')
          return { choices: [{ id: 'openai/gpt-x', label: 'OpenAI · gpt-x' }], images: [{ id: 'openai/gpt-image-x', label: 'OpenAI · gpt-image-x' }], notes: [] };
        if (cmd === 'set_block_version' && args.id === 2) {
          window.__tableView = { ...window.__tableView, version: args.version, data: args.version === 2 ? table2 : table, candidate: null };
          return window.__tableView;
        }
        if (cmd === 'set_block_version') {
          window.__b1 = { ...window.__b1, version: args.version, data: chart(args.version === 1 ? 'bar' : 'line') };
          return window.__b1;
        }
        if (cmd === 'set_block_caption') {
          window.__b1 = { ...window.__b1, caption: args.caption };
          return window.__b1;
        }
        if (cmd === 'new_block') return args.kind === 'photo' ? 3 : 2;
        if (cmd === 'block_view') return args.id === 1 ? window.__b1 : args.id === 3 ? photo(PNG) : window.__tableView;
        if (cmd === 'make_block') {
          await new Promise((r) => window.__release.push(r));
          if (args.id === 3) return photo(args.instruction.includes('svg') ? 'data:image/svg+xml;base64,PHN2ZyBvbmxvYWQ9IndpbmRvdy5fX3hzcz0xIi8+' : PNG);
          if (args.instruction.includes('없는')) return { ...window.__tableView, declined: '숫자가 있는 근거가 없습니다', dropped: 0 };
          if (args.compare) {
            window.__tableView = {
              ...window.__tableView, dropped: 0,
              versions: [...window.__tableView.versions, { version: 2, at: 4, model: args.model, request: args.instruction }],
            };
            return { ...window.__tableView, candidate: { version: 2, model: args.model, data: table2, image: null } };
          }
          return window.__tableView;
        }
        return { weight: 0, signals: 0, out_of_sync: false, now: args?.idle ? now : null, cards: null, review: null, predictions: null };
      },
    };
  }, DOC);

  await page.goto('http://localhost:1420');
  await page.evaluate(() => window.yeobaek.openPath('/서재/글/첫 글/본문.txt'));
  const calls = (cmd) => page.evaluate((cmd) => window.__calls.filter((c) => c.cmd === cmd), cmd);
  const doc = () => page.evaluate(() => window.yeobaek.view.state.doc.toString());
  const release = () => page.evaluate(() => window.__release.shift()());

  // 1) 자리 줄은 블록으로 그려진다(선 도표 v2). 본문 글은 그대로, 글은 HTML이 아니다
  await page.waitForSelector('.cm-block[data-id="1"] svg');
  assert.match(await page.textContent('.cm-block[data-id="1"] .blk-head'), /도표 1 · v2/);
  assert.strictEqual(await page.$$eval('.cm-block[data-id="1"] polyline', (l) => l.length), 1);
  assert.match(await page.textContent('.cm-block[data-id="1"] .blk-title'), /<img src=x/);
  assert.match(await page.textContent('.cm-block[data-id="1"] .blk-sources'), /자료 <b>굵게<\/b> https:\/\/example\.org\/a/);
  assert.strictEqual(await page.$('.cm-block img, .cm-block b, #block img'), null, '블록 글은 HTML이 아니다');
  assert.strictEqual(await page.evaluate(() => window.__xss), undefined);
  assert.strictEqual(await page.$('.cm-content :text("[[블록 1]]")'), null, '자리 줄 글은 보이지 않는다');
  assert.strictEqual(await doc(), DOC);

  // 2) 누르면 패널 "블록": 버전, 출처. 이전 버전을 누르면 그 버전(막대)으로
  assert.strictEqual(await page.isHidden('#block-section'), true);
  await page.click('.cm-block[data-id="1"]');
  await page.waitForSelector('#block-section:not([hidden])');
  assert.deepStrictEqual(
    await page.$$eval('#block .version', (bs) => bs.map((b) => [b.textContent, b.getAttribute('aria-current')])),
    [['v1', 'false'], ['v2', 'true']],
  );
  assert.match(await page.textContent('#block .versions'), /위치별 정확도를 막대로/);
  await page.click('#block .version[data-version="1"]');
  await page.waitForSelector('.cm-block[data-id="1"] rect.bar');
  assert.deepStrictEqual((await calls('set_block_version')).map((c) => c.args), [{ id: 1, version: 1 }]);
  assert.match(await page.textContent('.cm-block[data-id="1"] .blk-head'), /v1/);
  assert.strictEqual(await page.$$eval('.cm-block[data-id="1"] rect.bar', (r) => r.length), 2);

  // 3) 캡션은 사용자가 쓴다
  await page.fill('#block .blk-caption-form input', '그림 1. 위치별 정확도');
  await page.click('#block .blk-caption-form button');
  await page.waitForSelector('.cm-block[data-id="1"] .blk-caption');
  assert.strictEqual(await page.textContent('.cm-block[data-id="1"] .blk-caption'), '그림 1. 위치별 정확도');
  await page.click('#block .blk-panel-head .link');
  await page.waitForSelector('#block-section', { state: 'hidden' });

  // 4) 쓰는 칸에서 /표 …: 그 자리에 자리 줄(block 편집), 만드는 동안 계속 쓴다
  await page.click('.cm-line >> text=끝.');
  assert.strictEqual(await page.isHidden('#block-section'), true, '글을 눌러도 블록이 열리지 않는다');
  await page.keyboard.press('Control+End');
  await page.keyboard.press('Enter');
  await page.keyboard.press('Enter');
  await page.keyboard.press(' ');
  await page.waitForSelector('#write:not([hidden])');
  assert.match(await page.textContent('#write .quick'), /\/도표.*\/표.*\/인용/);
  await page.fill('#write textarea', '/표');
  await page.press('#write textarea', 'Enter');
  assert.match(await page.textContent('#notice'), /\/표 뒤에 적어/);
  // 칸 아래 항목을 빼고 보내면, 패널에서 고치거나 비교할 때도 그 항목은 빠진다
  await page.click('#write .chip[data-key="near"]');
  await page.fill('#write textarea', '/표 위치별 정확도');
  await page.press('#write textarea', 'Enter');
  await page.waitForSelector('.cm-block[data-id="2"]');
  assert.strictEqual(await page.isHidden('#write'), true);
  assert.deepStrictEqual((await calls('new_block')).map((c) => c.args), [{ kind: 'table' }]);
  assert.match(await doc(), /끝\.\n\n\[\[블록 2\]\]\n$/);
  assert.match(await page.textContent('.cm-block[data-id="2"]'), /만드는 중/);
  await page.keyboard.type('계속 쓴다', { delay: 30 });
  assert.match(await doc(), /\[\[블록 2\]\]\n계속 쓴다$/);
  await page.waitForTimeout(1300);
  const sent = (await calls('record_edits')).flatMap((c) => c.args.edits);
  assert.ok(sent.some((e) => e.via === 'block' && e.inserted.trim() === '[[블록 2]]'), '자리 줄은 block 편집');
  const mk = await calls('make_block');
  assert.strictEqual(mk.length, 1);
  assert.strictEqual(mk[0].args.instruction, '위치별 정확도');
  assert.strictEqual(mk[0].args.id, 2);
  assert.deepStrictEqual(mk[0].args.exclude, ['near']);
  assert.strictEqual(typeof mk[0].args.cursor, 'number');
  await release();
  await page.waitForSelector('.cm-block[data-id="2"] table');
  assert.deepStrictEqual(await page.$$eval('.cm-block[data-id="1"] .tick', (t) => t.slice(0, 5).map((x) => x.textContent)), ['0', '20', '40', '60', '80']);
  assert.deepStrictEqual(
    await page.$$eval('.cm-block[data-id="2"] td', (t) => t.map((x) => x.textContent)),
    ['처음', '75.8', '가운데', '53.8'],
  );
  if (process.argv[2]) await page.screenshot({ path: process.argv[2] });

  // 5) 패널에서 말로 고치기: 근거가 모자라면 만들지 않고 까닭을 보인다(버전은 그대로)
  await page.click('.cm-block[data-id="2"]');
  await page.waitForSelector('#block-section:not([hidden])');
  assert.match(await page.textContent('#block'), /근거 원문에 없는 숫자가 있는 행 1개를 뺐습니다/);
  await page.fill('#block textarea', '없는 자료로 다시');
  await page.click('#block .write-actions button');
  await page.waitForFunction(() => document.querySelector('#block').textContent.includes('고치는 중'));
  await release();
  await page.waitForFunction(() => document.querySelector('#block').textContent.includes('만들지 않았습니다: 숫자가 있는 근거가 없습니다'));
  assert.deepStrictEqual((await calls('make_block')).at(-1).args.exclude, ['near'], '고치기도 처음 뺀 항목을 뺀다');
  assert.ok(await page.$('.cm-block[data-id="2"] table'), '앞 버전은 그대로');

  // 6) 블록마다 모델 고르기와 비교: 지금 요청을 고른 모델로 한 번 더, 나란히 보고 고른다
  await page.waitForSelector('#block .blk-model option[value="openai/gpt-x"]', { state: 'attached' });
  assert.strictEqual(await page.isDisabled('#block .blk-model-row button'), true, '모델을 고르기 전에는 비교 못 함');
  await page.selectOption('#block .blk-model', 'openai/gpt-x');
  await page.click('#block .blk-model-row button');
  await page.waitForFunction(() => document.querySelector('#block').textContent.includes('고치는 중'));
  await release();
  await page.waitForSelector('#block .blk-compare');
  const cmp = (await calls('make_block')).at(-1).args;
  assert.deepStrictEqual([cmp.instruction, cmp.model, cmp.compare], ['위치별 정확도', 'openai/gpt-x', true]);
  assert.deepStrictEqual(cmp.exclude, ['near'], '비교도 처음 뺀 항목을 뺀다');
  assert.deepStrictEqual(
    await page.$$eval('#block .blk-side > p', (ps) => ps.map((p) => p.textContent)),
    ['지금 v1 · mock/m', '비교 v2 · openai/gpt-x'],
  );
  assert.strictEqual(await page.$$eval('#block .blk-side table', (t) => t.length), 2);
  assert.match(await page.textContent('.cm-block[data-id="2"] .blk-head'), /v1/, '고르기 전에는 지금 버전 그대로');
  await page.click('#block .blk-compare >> text=v2 쓰기');
  await page.waitForFunction(() => !document.querySelector('#block .blk-compare'));
  assert.deepStrictEqual((await calls('set_block_version')).at(-1).args, { id: 2, version: 2 });
  assert.match(await page.textContent('.cm-block[data-id="2"] .blk-title'), /다른 모델/);
  // 고른 모델은 그 블록에 남는다(고치기도 그 모델로)
  assert.strictEqual(await page.inputValue('#block .blk-model'), 'openai/gpt-x');
  await page.click('#block .blk-panel-head .link');

  // 7) /사진: 그림 블록. 그림 아래 "AI가 만든 그림 · 모델". 그림이 아닌 주소(SVG)는 그리지 않는다
  await page.click('.cm-line >> text=끝.');
  await page.keyboard.press('Control+End');
  await page.keyboard.press('Enter');
  await page.keyboard.press('Enter');
  await page.keyboard.press(' ');
  await page.waitForSelector('#write:not([hidden])');
  assert.match(await page.textContent('#write .quick'), /\/사진/);
  await page.fill('#write textarea', '/사진 안개 낀 숲길');
  await page.press('#write textarea', 'Enter');
  await page.waitForSelector('.cm-block[data-id="3"]');
  assert.deepStrictEqual((await calls('new_block')).at(-1).args, { kind: 'photo' });
  await release();
  await page.waitForSelector('.cm-block[data-id="3"] img');
  assert.match(await page.getAttribute('.cm-block[data-id="3"] img', 'src'), /^data:image\/png;base64,/);
  assert.strictEqual(await page.textContent('.cm-block[data-id="3"] figcaption'), 'AI가 만든 그림 · openai/gpt-image-x');
  assert.strictEqual((await calls('make_block')).at(-1).args.model, null, '사진은 사진 역할의 모델');
  if (process.argv[3]) await page.screenshot({ path: process.argv[3] });
  await page.click('.cm-block[data-id="3"]');
  await page.waitForSelector('#block-section:not([hidden])');
  assert.match(await page.$eval('#block .blk-model option', (o) => o.textContent), /사진 역할의 모델/);
  await page.waitForSelector('#block .blk-model option[value="openai/gpt-image-x"]', { state: 'attached' });
  assert.strictEqual(await page.$('#block .blk-model option[value="openai/gpt-x"]'), null, '사진 블록에는 그림 모델만');
  await page.fill('#block textarea', 'svg로');
  await page.click('#block .write-actions button');
  await release();
  await page.waitForFunction(() => document.querySelector('.cm-block[data-id="3"]').textContent.includes('그림 파일을 찾지 못했습니다'));
  assert.strictEqual(await page.$('.cm-block[data-id="3"] img'), null);
  assert.strictEqual(await page.evaluate(() => window.__xss), undefined);

  await browser.close();
  console.log('ALL OK');
})().catch((e) => { console.error(e); process.exit(1); });
