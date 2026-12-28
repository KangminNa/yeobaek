// 잃은 글 되살리기: 저장하지 못하고 꺼진 글이 있으면 본문 위에서 묻는다. 고르기 전에는 본문이 그대로다.
// 되살리기는 지금 글을 먼저 저장하고, 앱이 바꾼 파일을 다시 연다. 실패하면 지금 글 그대로다. 글은 HTML로 해석되지 않는다.
// 실행: ui에서 `npm run dev`를 띄운 뒤 `node e2e/lost.cjs [그림 경로]`.
const assert = require('assert');
const { start } = require('./lib/app.cjs');

(async () => {
  const { browser, page } = await start();
  await page.addInitScript(() => {
    const { opened } = window.__fake;
    const app = (window.__app = {
      files: { '/가.txt': '첫 문장.', '/나.txt': '나 글.', '/다.txt': '다 글.' },
      lost: { at_ms: new Date(2026, 11, 25, 9, 10).getTime(), lost: ' 잃은 <b>글</b>.', here: '', file: '본문.txt.판.txt' },
      fails: false,
    });
    window.__fake.install((cmd, args) => {
      if (cmd === 'setup_view') throw '시험';
      if (cmd === 'open_doc') return opened(args, { text: app.files[args.path], damaged: args.path === '/다.txt' ? '본문.txt.db.깨짐 <b>1</b>' : null, lost: args.path === '/가.txt' ? app.lost : null });
      if (cmd === 'save_doc') app.files[args.path] = args.text;
      if (cmd === 'restore_lost') {
        if (app.fails) throw '지금 글을 옛 판으로 남기지 못해 되살리지 않았습니다';
        app.before = app.files[args.path];
        app.files[args.path] = '첫 문장. 잃은 <b>글</b>. 끝.';
        app.lost = null;
        return 7;
      }
      if (cmd === 'drop_lost') return (app.lost = null);
      if (cmd === 'chat_view') return { turns: [], previous: null, context: [] };
      return { weight: 0, signals: 0, out_of_sync: false, now: null, cards: null, notice: null };
    });
  });
  const load = async () => {
    await page.goto('http://localhost:1421/');
    await page.waitForFunction(() => window.yeobaek);
    await page.evaluate(() => window.yeobaek.openPath('/가.txt'));
  };
  const doc = () => page.evaluate(() => window.yeobaek.view.state.doc.toString());
  const calls = (cmd) => page.evaluate((c) => window.__calls.filter((x) => x.cmd === c).length, cmd);

  // 1) 묻는다. 본문은 그대로고 커서는 본문에 있다. 다른 곳을 볼 수 있고 HTML로 해석하지 않는다
  await load();
  assert.match(await page.textContent('#lost'), /저장되지 않은 글이 있습니다\. 12월 25일.*9:10까지 쓴 것입니다\(13자\)/);
  assert.strictEqual(await doc(), '첫 문장.');
  assert.strictEqual(await page.evaluate(() => window.yeobaek.view.hasFocus), true);
  await page.click('#lost summary');
  assert.strictEqual(await page.textContent('.lost-text'), ' 잃은 <b>글</b>.');
  assert.strictEqual(await page.$('#lost b'), null);
  const box = await page.evaluate(() => {
    const b = (s) => document.querySelector(s).getBoundingClientRect();
    return { lost: b('#lost').bottom, top: b('#editor .cm-editor').top, bottom: b('#editor .cm-editor').bottom, end: b('#editor').bottom };
  });
  assert.ok(box.top >= box.lost - 1 && Math.abs(box.bottom - box.end) < 1, `본문을 가리거나 밀어내지 않는다 ${JSON.stringify(box)}`);
  if (process.argv[2]) await page.screenshot({ path: process.argv[2] });

  // 2) 되살리지 못하면 까닭을 알리고 그대로 둔다. 다시 누를 수 있다
  await page.evaluate(() => (window.__app.fails = true));
  await page.click('text=되살리기');
  await page.waitForFunction(() => document.querySelector('#notice').textContent.includes('되살리지 못했습니다'));
  assert.strictEqual(await doc(), '첫 문장.');
  assert.strictEqual(await page.isEnabled('text=되살리기'), true);

  // 3) 그사이 더 쓴 글을 저장한 다음 되살린다. 커서는 마지막으로 치던 자리
  await page.evaluate(() => (window.__app.fails = false));
  await page.click('.cm-content');
  await page.keyboard.press('Control+End');
  await page.keyboard.type(' new');
  await page.click('text=되살리기');
  await page.waitForFunction(() => document.querySelector('#lost').hidden);
  assert.strictEqual(await page.evaluate(() => window.__app.before), '첫 문장. new');
  assert.strictEqual(await doc(), '첫 문장. 잃은 <b>글</b>. 끝.');
  assert.strictEqual(await page.evaluate(() => window.yeobaek.view.state.selection.main.head), 7);
  assert.strictEqual(await page.textContent('#saved'), '저장됨');

  // 4) 그대로 두기: 본문은 그대로, 줄이 사라지고 어디 있는지 알린다. 다른 글로 가면 묻는 줄도 사라진다
  await load();
  await page.click('text=그대로 두기');
  await page.waitForFunction(() => document.querySelector('#lost').hidden);
  assert.match(await page.textContent('#notice'), /\.yeobaek\/판\/본문\.txt\.판\.txt/);
  assert.deepStrictEqual([await doc(), await calls('drop_lost'), await calls('restore_lost')], ['첫 문장.', 1, 0]);
  await load();
  assert.strictEqual(await page.isVisible('#lost'), true);
  await page.evaluate(() => window.yeobaek.openPath('/나.txt'));
  assert.strictEqual(await page.isVisible('#lost'), false);

  // 5) 기록이 깨졌으면 본문을 열고 알린다. 누르면 사라지고 본문으로 돌아간다. 다른 글로 가도 사라진다
  const damaged = () => page.evaluate(() => window.yeobaek.openPath('/다.txt'));
  await damaged();
  assert.strictEqual(await doc(), '다 글.');
  assert.match(await page.textContent('#lost'), /본문은 그대로입니다.*\.yeobaek\/본문\.txt\.db\.깨짐 <b>1<\/b>/s);
  if (process.argv[2]) await page.screenshot({ path: process.argv[2].replace(/(\.png)?$/, '-damaged.png') });
  await page.click('text=알겠습니다');
  assert.strictEqual(await page.isVisible('#lost'), false);
  assert.strictEqual(await page.evaluate(() => window.yeobaek.view.hasFocus), true);
  await damaged();
  await page.evaluate(() => window.yeobaek.openPath('/나.txt'));
  assert.strictEqual(await page.isVisible('#lost'), false);
  await browser.close();
  console.log('ok');
})().catch((e) => {
  console.error(e);
  process.exit(1);
});
