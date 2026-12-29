// 변환 시험: 연 글에만 버튼이 있다. 도표를 PNG로 그려 보내고, 문장 변경 수와 점검 목록, 미리보기(스크립트가 돌지 않는 틀)를 보인다.
// 서식째 복사는 HTML과 글을 함께 담는다. 누르기 전에는 저장하지 않는다. 문장이 달라졌으면 복사도 저장도 잠근다.
// Tauri 백엔드는 가짜다. 실행: ui에서 `npm run dev`를 띄운 뒤 `node e2e/convert.cjs [스크린샷 경로]`.
const assert = require('assert');
const { start, menu } = require('./lib/app.cjs');

(async () => {
  const { browser, page } = await start({ height: 1100 });
  await page.addInitScript(() => {
    const { opened } = window.__fake;
    const data = { kind: 'chart', title: 't', columns: ['해', '기온'], rows: [['2024', '27'], ['2025', '29']], row_sources: [1, 1], sources: [], chart: { type: 'bar', x: 0, y: [1], log: false }, quote: null };
    const block = { id: 1, kind: 'chart', caption: '', version: 1, data, versions: [], declined: null, dropped: 0, image: null, candidate: null };
    window.__changed = 0;
    window.__fake.install(async (cmd, args) => {
      if (cmd === 'convert_start') return { title: '나무 이야기', paper: { blind: false, title_en: '', keywords: '', authors: [{ name: '홍길동', name_en: '', org: '', org_en: '', email: '' }] } };
      if (cmd === 'convert_doc') {
        const a = args.ask;
        if (a.title === '느린') await new Promise((r) => setTimeout(r, 500));
        return {
          preview: `<!DOCTYPE html><body><h1>${a.title}</h1><p>본문</p><script>parent.__xss=1</script><img src=x onerror="parent.__xss=1"></body>`,
          rich: '<p>본문</p>', plain: '본문', source: a.format === 'html' ? '<html>' : '# 글',
          audit: { sentences: 3, changed: window.__changed, examples: window.__changed ? ['달라진 줄'] : [] },
          changes: ['블록을 그림 1개로'], blanks: ['<img src=y onerror="window.__xss=1">'], before: [], saved: a.save ? '/서재/글/나무 이야기/변환/블로그-HTML' : null,
        };
      }
      if (cmd === 'open_doc') return opened(args, { title: '나무 이야기?', text: '본문\n[[블록 1]]', purpose: window.__purpose ?? { kind: 'essay', fields: [], version: 0, layouts: { paper: [], essay: [] } }, blocks: [block] });
      if (cmd === 'record_edits') return { weight: 1, signals: 0, out_of_sync: false, now: null, cards: null, review: null };
      if (cmd === 'set_review') return { on: false, claims: [], waiting: 0 };
      return null;
    });
  });
  await page.goto('/');
  const asks = () => page.evaluate(() => window.__calls.filter((c) => c.cmd === 'convert_doc').map((c) => c.args.ask));
  const audited = (re) => page.waitForFunction((re) => new RegExp(re).test(document.querySelector('.convert-audit').textContent), re);
  assert.ok(await page.isHidden('#convert-open'));
  await page.evaluate(() => window.yeobaek.openPath('/서재/글/나무 이야기/본문.txt'));
  await page.waitForSelector('#convert-open:not([hidden])', { state: 'attached' });
  // 막대에는 제목, 어느 파일인지는 올려 보면
  assert.deepStrictEqual([await page.textContent('#title'), await page.getAttribute('#title', 'title')], ['나무 이야기?', '/서재/글/나무 이야기/본문.txt']);
  await page.click('.cm-content');
  await page.keyboard.press('Control+Home');
  await page.keyboard.type('x');
  await menu(page, '#convert-open');
  await audited('문장 3개 확인 · 문장 변경 0곳');

  // 쓴 것을 먼저 보내고, 도표는 PNG로
  const order = await page.evaluate(() => window.__calls.map((c) => c.cmd));
  assert.ok(order.indexOf('record_edits') < order.indexOf('convert_doc'));
  const first = (await asks())[0];
  assert.deepStrictEqual([first.format, first.title, first.save], ['html', '나무 이야기', false]);
  const png = Buffer.from(first.charts['1'], 'base64');
  assert.strictEqual(png.subarray(1, 4).toString(), 'PNG');
  assert.deepStrictEqual([png.readUInt32BE(16), png.readUInt32BE(20)], [1120, 520]);
  if (process.argv[2]) require('fs').writeFileSync(`${process.argv[2]}.chart.png`, png);

  // 미리보기는 막힌 틀. 스크립트는 돌지 않고 점검 글은 HTML이 아니다
  await page.frameLocator('.convert-preview').locator('h1:has-text("나무 이야기")').waitFor();
  assert.strictEqual(await page.getAttribute('.convert-preview', 'sandbox'), '');
  assert.strictEqual(await page.$('.convert-lists img'), null);
  await page.waitForTimeout(200);
  assert.strictEqual(await page.evaluate(() => window.__xss), undefined);
  if (process.argv[2]) await page.screenshot({ path: process.argv[2] });

  // 서식째 복사: 두 가지를 함께
  await page.evaluate(() => {
    document.addEventListener('copy', () => (window.__late = true));
    const set = DataTransfer.prototype.setData;
    window.__clip = {};
    DataTransfer.prototype.setData = function (t, v) { window.__clip[t] = v; return set.call(this, t, v); };
  });
  await page.click('button:has-text("서식째 복사")');
  assert.match(await page.textContent('#convert .setup-msg'), /^복사했습니다/);
  assert.deepStrictEqual(await page.evaluate(() => window.__clip), { 'text/plain': '본문', 'text/html': '<p>본문</p>' });
  assert.ok(!(await asks()).some((a) => a.save), '누르기 전에는 저장하지 않는다');
  await page.click('button:has-text("파일로 저장")');
  await page.waitForFunction(() => /저장했습니다: .*변환\/블로그-HTML/.test(document.querySelector('#convert .setup-msg').textContent));

  // 마크다운, 제목 고치기. 늦게 온 답은 버린다
  await page.check('#convert input[value=markdown]');
  await page.waitForFunction(() => !document.querySelector('#convert .convert-actions button:nth-child(2)').disabled);
  assert.ok(await page.isHidden('button:has-text("서식째 복사")'));
  await page.fill('#convert input[type=text]', '느린');
  assert.ok(await page.isDisabled('button:has-text("파일로 저장")'), '바뀐 제목으로 다시 만들 때까지 잠근다');
  await page.waitForTimeout(350);
  await page.fill('#convert input[type=text]', '새 제목');
  await page.frameLocator('.convert-preview').locator('h1:has-text("새 제목")').waitFor();
  await page.waitForTimeout(500);
  assert.strictEqual(await page.frameLocator('.convert-preview').locator('h1').textContent(), '새 제목');

  // 고친 제목은 블로그 형식에서도 남는다
  const kept = await page.evaluate(() => window.__calls.filter((c) => c.cmd === 'save_paper_info').at(-1).args);
  assert.deepStrictEqual([kept.path, kept.info.title, kept.info.authors[0].name], ['/서재/글/나무 이야기/본문.txt', '새 제목', '홍길동']);

  // PDF와 Word는 복사가 없고 저장만 있다
  for (const f of ['pdf', 'docx']) {
    await page.check(`#convert input[value=${f}]`);
    await page.waitForFunction(() => [...document.querySelectorAll('#convert .convert-actions button')].some((b) => b.textContent === '파일로 저장' && !b.disabled));
    assert.strictEqual((await asks()).at(-1).format, f);
    assert.strictEqual(await page.locator('#convert .convert-actions button:visible').count(), 1);
  }

  // 목적이 논문이 아니면 학회 형식은 단추 뒤에 있다. 누르면 펴지고 초점이 남는다
  assert.ok(await page.isHidden('#convert input[value=kcc]'));
  await page.click('button:has-text("학회 형식 보기")');
  assert.ok(await page.isVisible('#convert input[value=acm]'));
  assert.ok(await page.isHidden('button:has-text("학회 형식 보기")'));
  assert.strictEqual(await page.evaluate(() => document.activeElement.value), 'docx');

  // 학회 형식에서만 저자 칸이 보이고, 그 값이 간다
  assert.ok(await page.isHidden('.paper-form'));
  assert.strictEqual((await asks()).at(-1).paper, null);
  await page.check('#convert input[value=kcc]');
  assert.strictEqual(await page.inputValue('.paper-author input'), '홍길동', '적어 둔 저자');
  await page.click('button:has-text("저자 더하기")');
  await page.locator('.paper-author').nth(1).locator('input').first().fill('<b>김</b>');
  await page.fill('.paper-form input[aria-label="영문 제목"]', 'Trees');
  await page.check('.paper-form input[type=checkbox]');
  await page.waitForFunction(() => window.__calls.filter((c) => c.cmd === 'convert_doc').at(-1).args.ask.paper?.title_en === 'Trees' && window.__calls.filter((c) => c.cmd === 'convert_doc').at(-1).args.ask.paper.blind);
  const info = (await asks()).at(-1).paper;
  assert.deepStrictEqual(info.authors.map((a) => a.name), ['홍길동', '<b>김</b>']);
  await page.locator('.paper-author').first().locator('button').click();
  await page.waitForFunction(() => window.__calls.at(-1).args.ask?.paper?.authors.length === 1);
  if (process.argv[2]) await page.screenshot({ path: `${process.argv[2]}.paper.png` });

  // 문장이 달라졌으면 잠근다
  await page.evaluate(() => { window.__changed = 2; });
  await page.check('#convert input[value=html]');
  await audited('문장 변경 2곳');
  for (const b of ['서식째 복사', 'HTML 복사', '파일로 저장']) assert.ok(await page.isDisabled(`button:has-text("${b}")`), b);
  await page.keyboard.press('Escape');
  assert.ok(await page.isHidden('#convert'));

  // 논문이면 처음부터 보인다. 직접 적은 종류도, 종류 칸이 없던 옛 논문도. 블로그는 칸 모양이 논문이었어도 아니다
  for (const [kind, genre, seen] of [['essay', '학위 논문', true], ['paper', null, true], ['paper', '블로그', false]]) {
    await page.evaluate((p) => { window.__purpose = p; }, { kind, fields: genre ? [['글 종류', genre]] : [], version: 1, layouts: { paper: [], essay: [] } });
    await page.evaluate((g) => window.yeobaek.openPath(`/서재/글/${g}/본문.txt`), genre ?? '옛 논문');
    await menu(page, '#convert-open');
    await audited('문장 변경');
    assert.strictEqual(await page.isVisible('#convert input[value=ieee]'), seen, `${kind} ${genre}`);
    await page.keyboard.press('Escape');
  }
  await browser.close();
  console.log('ALL OK');
})().catch((e) => { console.error(e); process.exit(1); });
