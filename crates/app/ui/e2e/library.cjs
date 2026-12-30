// 서재 시험: 패널의 "서재"에서 찾으면 자료·내 글·지난 대화 조각이 출처와 함께 보인다.
// 대화 조각은 날짜와 누가 한 말인지(당신/모델)를 나눠 적는다. 조각은 HTML이 아니다.
// "자료 넣기"는 열기 대화상자에서 여러 파일을 고르고, 경로만 add_materials로 건넨다. 결과를 한 줄로 알린다.
// 서재가 없으면 앱이 준 까닭을 그대로 보여준다.
// Tauri 백엔드는 가짜다. 실행: ui에서 `npm run dev`를 띄운 뒤 `node e2e/library.cjs [스크린샷 경로]`.
const assert = require('assert');
const { start, unfold } = require('./lib/app.cjs');

(async () => {
  const { browser, page } = await start({ at: { drawer: true } });
  await page.addInitScript(() => {
    window.__pick = null;
    window.__noLibrary = false;
    const at = new Date(2026, 11, 3, 14, 0).getTime();
    const hits = [
      { kind: 'material', title: '위치 인코딩.pdf', locator: '자료/위치 인코딩.pdf', page: 3, at_ms: null, speaker: null, text: '…', snippet: '…긴 문맥에서 가운데 정보를 놓친다 <img src=x onerror="window.__xss=1">…', score: 31 },
      { kind: 'writing', title: '서론 초고', locator: '글/서론 초고/본문.txt', page: null, at_ms: null, speaker: null, text: '…', snippet: '문맥 길이가 길어질수록', score: 22 },
      { kind: 'session', title: '논문', locator: '세션/claude-code/논문/abc.jsonl#u1', page: null, at_ms: at, speaker: 'user', text: '…', snippet: '가운데를 놓치는 건 위치 때문 아닐까', score: 21 },
      { kind: 'session', title: '논문', locator: '세션/claude-code/논문/abc.jsonl#m1', page: null, at_ms: at, speaker: 'model', text: '…', snippet: '그 관찰은 여러 논문에서 보고되었습니다', score: 20 },
    ];
    window.__fake.install(async (cmd, args) => {
      if (cmd === 'setup_view')
        return { first_run: false, keys: [{ provider: 'anthropic', name: 'Anthropic', source: 'keychain', placeholder: 'sk-ant-…' }], keychain_error: null, models: { chat: 'a', auto: 'a', make: 'a', photo: '' }, choices: [], images: [], links: [], library: '/home/me/여백', default_library: '/home/me/여백', sessions: { found: 0, projects: 0, enabled: false, imported_turns: 0 } };
      if (cmd === 'plugin:dialog|open') return window.__pick;
      if (cmd === 'search_library') {
        if (window.__noLibrary) throw '서재를 먼저 골라 주세요';
        return args.query.includes('없는') ? [] : hits;
      }
      if (cmd === 'add_materials')
        return {
          added: [{ path: '자료/a.pdf', existed: false }, { path: '자료/b.docx', existed: false }, { path: '자료/c.txt', existed: true }],
          failed: [],
          indexed: { read: 2, unchanged: 5, removed: 0, failed: ['자료/b.docx: word/document.xml이 없습니다'] },
        };
      return null;
    });
  });

  await page.goto('/');
  // 0) 한 번도 펴지 않았어도 색인하지 못한 파일은 알린다
  await page.evaluate(() => window.__emit('library-indexed', { read: 0, removed: 0, failed: ['깨진.pdf: 읽지 못함'] }));
  await page.waitForSelector('#library-status >> text=읽지 못함 1');
  await unfold(page, 'library');
  await page.waitForSelector('#library-search');
  const calls = (cmd) => page.evaluate((cmd) => window.__calls.filter((c) => c.cmd === cmd), cmd);

  // 1) 찾기: 네 가지 조각, 출처, 누가 한 말인지
  await page.fill('#library-query', '가운데 정보');
  await page.press('#library-query', 'Enter');
  await page.waitForSelector('.hit');
  assert.deepStrictEqual((await calls('search_library')).map((c) => c.args.query), ['가운데 정보']);
  const items = await page.$$eval('.hit', (ls) => ls.map((l) => ({ kind: l.dataset.kind, head: l.querySelector('p').textContent, url: l.querySelector('.url').textContent })));
  assert.deepStrictEqual(items.map((i) => i.head), [
    '자료 위치 인코딩.pdf 3쪽',
    '내 글 「서론 초고」',
    '대화 12월 3일 대화(논문)에서 당신이 한 말',
    '대화 12월 3일 대화(논문)에서 모델이 한 말',
  ]);
  assert.strictEqual(items[0].url, '자료/위치 인코딩.pdf · 3쪽');
  assert.strictEqual(await page.$$eval('#library-hits img', (x) => x.length), 0, '조각은 HTML이 아니다');
  assert.ok((await page.textContent('.hit .snippet')).includes('<img'));
  assert.strictEqual(await page.evaluate(() => window.__xss), undefined);

  // 2) 없으면 그렇다고 말한다
  await page.fill('#library-query', '없는 낱말');
  await page.click('#library-search button');
  await page.waitForSelector('#library-hits >> text=찾지 못했습니다');

  // 3) 자료 넣기: 여러 파일을 고르면 경로만 건넨다. 결과 한 줄
  await page.evaluate(() => (window.__pick = ['/home/me/받은 파일/a.pdf', '/home/me/받은 파일/b.docx', '/home/me/c.txt']));
  await page.click('#library-add');
  await page.waitForFunction(() => document.querySelector('#library-status').textContent.includes('넣었습니다'));
  const open = (await calls('plugin:dialog|open')).at(-1).args.options;
  assert.strictEqual(open.multiple, true);
  assert.ok(open.filters[0].extensions.includes('pdf') && open.filters[0].extensions.includes('docx'));
  assert.deepStrictEqual((await calls('add_materials'))[0].args.paths, ['/home/me/받은 파일/a.pdf', '/home/me/받은 파일/b.docx', '/home/me/c.txt']);
  assert.strictEqual(await page.textContent('#library-status'), '자료 2개를 넣었습니다 · 1개는 이미 있음 · 읽지 못함 1개');
  assert.ok((await page.getAttribute('#library-status', 'title')).includes('document.xml'));

  // 4) 고르지 않고 닫으면 아무것도 하지 않는다
  await page.evaluate(() => (window.__pick = null));
  await page.click('#library-add');
  await page.waitForTimeout(100);
  assert.strictEqual((await calls('add_materials')).length, 1);

  // 5) 서재가 없으면 까닭을 보인다
  await page.evaluate(() => (window.__noLibrary = true));
  await page.fill('#library-query', '아무거나');
  await page.press('#library-query', 'Enter');
  await page.waitForSelector('#library-hits .warn >> text=서재를 먼저 골라 주세요');

  // 6) 접으면 찾기 칸은 숨고, 색인하지 못한 파일은 접은 채로도 알린다. 편 것은 다시 켜도 편 채다
  await page.click('#library .fold > summary');
  assert.strictEqual(await page.isVisible('#library-query'), false);
  await page.evaluate(() => window.__emit('library-indexed', { read: 0, removed: 0, failed: ['깨진.pdf: 읽지 못함'] }));
  await page.waitForSelector('#library-status >> text=읽지 못함 1');
  await page.click('#library .fold > summary');
  await page.waitForFunction(() => localStorage.getItem('yeobaek.folds') === '["purpose-section","now-section","library"]');
  await page.reload();
  await page.waitForSelector('#library-query');
  assert.deepStrictEqual(await page.$$eval('.fold', (fs) => fs.filter((f) => f.open).map((f) => f.closest('section').id)), ['purpose-section', 'now-section', 'library']);

  // 다시 결과를 띄워 사진을 남긴다
  await page.evaluate(() => (window.__noLibrary = false));
  await page.fill('#library-query', '가운데 정보');
  await page.press('#library-query', 'Enter');
  await page.waitForSelector('.hit');
  if (process.argv[2]) await page.screenshot({ path: process.argv[2] });
  console.log('library e2e ok');
  await browser.close();
})().catch((e) => {
  console.error(e);
  process.exit(1);
});
