// 글을 바꾸는 사이의 시험: 늦게 온 저장이 다른 글에 쓰지 않는다, 앞 글의 저자를 새 글에 쓰지 않는다,
// 덮는 화면이 열린 동안 뒤의 화면으로 초점이 가지 않는다, 앞 글의 "읽는 중"이 새 글에 남지 않는다.
// 가짜 앱은 진짜처럼 열린 글의 경로와 부탁의 경로가 다르면 거절한다. 실행: `node e2e/switch.cjs`.
const { chromium } = require('playwright');
const assert = require('assert');

(async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  page.on('dialog', (d) => d.accept());
  page.on('pageerror', (e) => { console.error('PAGE ERROR', e.message); process.exitCode = 1; });
  await page.addInitScript(() => {
    let id = 0;
    const who = (name) => ({ blind: false, title_en: '', keywords: '', authors: [{ name, name_en: '', org: '', org_en: '', email: '' }] });
    const app = (window.__app = { path: null, files: { '/가.txt': '가 글', '/나.txt': '나 글' }, paper: { '/가.txt': who('가저자'), '/나.txt': who('나저자') }, hold: {}, wait: {}, calls: [] });
    const now = { focus: [], hesitations: [], purpose: { has_topic: false, covered: [], missing: [], avoided: [] }, today: { typed: 0, doc_chars: 3 }, next: { weight: 0, threshold: 5, waiting_on: ['weight'] } };
    const reading = { done: null, rows: [], claims: [], unquoted: 0, fit: { has_topic: false, covered: [], missing: [], avoided: [] }, stale: false, chars: 900, min_chars: 300 };
    window.__release = (cmd) => { delete app.hold[cmd]; for (const f of app.wait[cmd] ?? []) f(); app.wait[cmd] = []; };
    window.__TAURI_INTERNALS__ = {
      transformCallback: () => ++id,
      invoke: async (cmd, args) => {
        args = JSON.parse(JSON.stringify(args ?? {}));
        app.calls.push({ cmd, args });
        if (app.hold[cmd]) await new Promise((r) => (app.wait[cmd] ??= []).push(r));
        if (['record_edits', 'resync', 'save_doc', 'convert_doc', 'convert_start', 'save_paper_info'].includes(cmd) && args.path !== undefined && args.path !== app.path) throw '그사이 다른 글을 열었습니다';
        if (cmd === 'plugin:event|listen') return 1;
        if (cmd === 'initial_path') return null;
        if (cmd === 'save_doc') { app.files[app.path] = args.text; return null; }
        if (cmd === 'save_paper_info') { app.paper[app.path] = args.info; return null; }
        if (cmd === 'convert_start') { if (app.broken) throw '못 읽음'; return { title: app.path, paper: app.paper[app.path] }; }
        if (cmd === 'convert_doc') {
          if (args.path === undefined && args.ask.paper) app.paper[app.path] = args.ask.paper; // 예전 방식
          return { preview: '', rich: '', plain: '', source: '', audit: { sentences: 1, changed: 0, examples: [] }, changes: [], blanks: [], before: [], saved: null };
        }
        if (cmd === 'reading_view' || cmd === 'read_draft') return app.path ? reading : null;
        if (cmd === 'open_doc') {
          app.path = args.path;
          return { path: args.path, text: app.files[args.path], now, cards: [], chat: { turns: [], previous: null, context: [] }, purpose: { kind: 'essay', fields: [], version: 0, layouts: { paper: [], essay: [] } }, review: { on: false, claims: [], waiting: 0 }, predictions: { open: [], hits: 0, missed: 0, recent: [] }, blocks: [] };
        }
        if (cmd === 'record_edits') return { weight: 1, signals: 0, out_of_sync: false, now: null, cards: null, review: null };
        if (cmd === 'chat_view') return { turns: [], previous: null, context: [] };
        if (cmd === 'ask') return { id: 1, at: 0, question: args.question, items: [], blocked: 0, error: null, model: 'm' };
        if (cmd === 'set_review') return { on: false, claims: [], waiting: 0 };
        return null;
      },
    };
  });
  await page.goto('http://localhost:1420');
  const open = (p) => page.evaluate((p) => window.yeobaek.openPath(p), p);
  const app = () => page.evaluate(() => { const { files, paper, path } = window.__app; return { files, paper, path }; });
  const hold = (c) => page.evaluate((c) => { window.__app.hold[c] = true; }, c);
  const release = (c) => page.evaluate((c) => window.__release(c), c);
  const failed = [];
  const check = async (name, f) => { try { await f(); } catch (e) { failed.push(`${name}: ${e.message.split('\n')[0]}`); } };

  await open('/가.txt');
  // 1) 멈춤 기록이 도는 사이 다른 글을 열면, 뒤따르는 자동 저장이 새 글에 앞 글을 쓰지 않는다
  await page.click('.cm-content');
  await page.keyboard.type('X');
  await page.waitForTimeout(1500);
  await hold('record_edits');
  await page.waitForFunction(() => window.__app.calls.some((c) => c.cmd === 'record_edits' && c.args.idle && window.__app.wait.record_edits?.length));
  await hold('open_doc');
  const opening = open('/나.txt');
  await page.waitForTimeout(100);
  await page.keyboard.type('잃을 글');
  await page.evaluate(() => { window.__app.path = '/나.txt'; }); // 앱은 이미 새 글로 바뀌었고 답만 늦다
  await release('record_edits');
  await page.waitForTimeout(200);
  await release('open_doc');
  await opening;
  await page.waitForTimeout(200);
  await check('다른 글에 덮어쓰기', async () => assert.strictEqual((await app()).files['/나.txt'], '나 글'));
  await check('여는 동안 쓴 글', async () => assert.strictEqual((await page.evaluate(() => window.yeobaek.view.state.doc.toString())), '나 글'));

  // 2) 변환: 앞 글의 저자를 새 글에 쓰지 않는다
  await page.click('#convert-open');
  await page.check('#convert input[value=kcc]');
  await page.waitForFunction(() => document.querySelector('.paper-author input').value === '나저자');
  // 고치자마자 다른 형식으로 바꾸고 닫아도 남는다
  await page.locator('.paper-author input').nth(1).fill('나대학');
  await page.check('#convert input[value=pdf]');
  await page.keyboard.press('Escape');
  await page.waitForTimeout(500);
  await check('막 고친 저자', async () => assert.strictEqual((await app()).paper['/나.txt'].authors[0].org, '나대학'));
  await page.click('#convert-open');
  await page.check('#convert input[value=kcc]');
  await page.waitForTimeout(500);
  await page.keyboard.press('Escape');
  await open('/가.txt');
  await hold('convert_start');
  await page.click('#convert-open');
  await page.check('#convert input[value=ieee]'); // 불러오기 전에 형식을 바꾸고
  await page.waitForTimeout(400);
  await release('convert_start');
  await page.waitForTimeout(400);
  await check('불러오기 전 형식 바꾸기', async () => {
    assert.strictEqual((await app()).paper['/가.txt'].authors[0].name, '가저자');
    assert.strictEqual(await page.locator('.paper-author input').first().inputValue(), '가저자');
  });
  await page.keyboard.press('Escape');
  await open('/나.txt');
  await page.evaluate(() => { window.__app.broken = true; });
  await page.click('#convert-open');
  await page.waitForTimeout(200);
  await page.check('#convert input[value=acm]');
  await page.waitForTimeout(300);
  await page.keyboard.press('Escape');
  await page.waitForTimeout(100);
  await check('읽지 못한 글', async () => assert.strictEqual((await app()).paper['/나.txt'].authors[0].name, '나저자'));
  await page.evaluate(() => { window.__app.broken = false; });

  // 3) 늦게 온 답과 Tab이 뒤의 화면으로 초점을 옮기지 않는다
  await hold('ask');
  await page.fill('#question', '물음');
  await page.keyboard.press('Enter');
  await page.waitForFunction(() => window.__app.wait.ask?.length);
  await page.click('#convert-open');
  await page.waitForTimeout(300);
  await release('ask');
  await page.waitForTimeout(300);
  const inside = () => page.evaluate(() => document.querySelector('#convert').contains(document.activeElement) || document.activeElement === document.body);
  await check('늦은 답', async () => assert.ok(await inside()));
  await page.focus('#convert input[type=text]');
  await page.keyboard.press('Shift+Tab');
  await check('Shift+Tab', async () => assert.ok(await inside()));
  await page.focus('#convert input[type=text]');
  await page.keyboard.press('Escape');
  await check('닫은 뒤 초점', async () => assert.strictEqual(await page.evaluate(() => document.activeElement.id), 'convert-open'));

  // 4) 앞 글을 읽히는 중에 글을 바꿔도 새 글의 단추가 풀린다
  await hold('read_draft');
  await page.click('#reading-go');
  await page.waitForFunction(() => window.__app.wait.read_draft?.length);
  await open('/가.txt');
  await release('read_draft');
  await page.waitForTimeout(300);
  await check('읽혀 보기 단추', async () => assert.ok(await page.isEnabled('#reading-go')));

  await browser.close();
  if (failed.length) { console.error(failed.join('\n')); process.exit(1); }
  console.log('ALL OK');
})().catch((e) => { console.error(e); process.exit(1); });
