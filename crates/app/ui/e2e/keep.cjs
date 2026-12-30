// 글을 잃지 않는 시험: 언제 떠나도(다른 글, 닫기, 앱이 묻지 않고 꺼짐) 화면에 보이던 글이 파일에 있다.
// 가짜 앱은 진짜처럼 편집을 받아 본문 사본을 따라가고, 어긋나면 어긋났다고 답한다. 사본이 화면과 같은지도 본다.
// 실행: ui에서 `npm run dev`를 띄운 뒤 `node e2e/keep.cjs [이름의 일부]`.
const assert = require('assert');
const { start } = require('./lib/app.cjs');

function fakeApp() {
  const { now, opened } = window.__fake;
  const app = (window.__app = { path: null, files: { '/가.txt': '가 글.', '/나.txt': '나 글.' }, mirror: '', oos: false, unsaved: false, resending: false, resyncs: 0, recorded: '', saveFails: false, recordFails: false, delay: 0, notice: null });
  const status = (more) => ({ weight: 0, signals: 0, out_of_sync: app.oos, now: null, cards: null, notice: null, ...more });
  window.__close = () => window.__emit('close-requested', null);
  /** 맥에서 Dock으로 끔: 화면에 묻지 않고 앱이 든 사본으로 저장한다(session.rs leave). 파일의 글을 돌려준다 */
  window.__killed = () => (app.oos || !app.unsaved ? app.files[app.path] : app.mirror);
  window.__fake.install(async (cmd, args) => {
    if (cmd === 'setup_view') throw '시험';
    if (['record_edits', 'resync', 'save_doc'].includes(cmd) && args.path !== app.path) throw '그사이 다른 글을 열었습니다';
    if (cmd === 'open_doc') {
      Object.assign(app, { path: args.path, mirror: app.files[args.path], oos: false, unsaved: false, resending: false });
      return opened(args, { text: app.mirror });
    }
    if (cmd === 'record_edits') {
      if (args.edits.length) { app.unsaved = true; app.oos ||= app.resending; }
      for (const e of args.edits) {
        if (app.oos) continue;
        if (app.mirror.slice(e.pos, e.pos + e.deleted.length) !== e.deleted || e.pos > app.mirror.length) app.oos = true;
        else app.mirror = app.mirror.slice(0, e.pos) + e.inserted + app.mirror.slice(e.pos + e.deleted.length);
      }
      if (app.recordFails) { if (args.edits.length) app.resending = app.oos = true; throw '기록하지 못했습니다'; }
      if (args.edits.length) app.resending = false;
      app.recorded += args.edits.map((e) => e.inserted).join('');
      const st = status({ now: args.idle ? now : null });
      if (app.delay) await new Promise((r) => setTimeout(r, app.delay));
      return st;
    }
    if (cmd === 'resync') { Object.assign(app, { mirror: args.text, oos: false, resyncs: app.resyncs + 1 }); return status(); }
    if (cmd === 'save_doc') {
      if (app.saveFails) throw '저장하지 못했습니다: 디스크가 가득 찼습니다';
      app.files[app.path] = app.mirror = args.text;
      app.oos = app.unsaved = false;
      return status({ notice: app.notice });
    }
    if (cmd === 'chat_view') return { turns: [], previous: null, context: [] };
    if (cmd.startsWith('close_')) return null;
    return status();
  });
}

const A = '/가.txt';
const tests = {
  async '고치자마자 다른 글을 열면 묻지 않고 저장한다'(t) {
    await t.type(' 방금 쓴 문장.');
    await t.open('/나.txt');
    const s = await t.state();
    assert.deepStrictEqual([s.files[A], s.doc, s.asked], ['가 글. 방금 쓴 문장.', '나 글.', 0]);
  },
  async '저장하지 못하면 묻는다: 계속 쓰기면 그대로, 저장하지 않고 열기면 넘어간다'(t) {
    await t.set({ saveFails: true });
    await t.type(' 실패.');
    await t.open('/나.txt');
    let s = await t.state();
    assert.deepStrictEqual([s.doc, s.label, s.asked], ['가 글. 실패.', '저장 못 함', 1]);
    assert.match(s.notice, /^저장하지 못했습니다: 디스크/);
    await t.page.evaluate(() => (window.__answer = 'leave'));
    await t.open('/나.txt');
    s = await t.state();
    assert.deepStrictEqual([s.doc, s.label, s.asked], ['나 글.', '저장됨', 2]);
  },
  async '저장하지 못했을 때 다시 저장을 고르면 저장하고 넘어간다'(t) {
    await t.set({ saveFails: true });
    await t.type(' 다시.');
    // 물음에 답하기 전에 까닭이 사라졌다
    await t.page.evaluate(() => Object.defineProperty(window, '__answer', { get() { window.__app.saveFails = false; return 'retry'; } }));
    await t.open('/나.txt');
    const s = await t.state();
    assert.deepStrictEqual([s.files[A], s.doc, s.asked], ['가 글. 다시.', '나 글.', 1]);
  },
  async '한글 낱말 하나만 치고 닫거나 다른 글을 열어도 그 낱말이 있다'(t) {
    for (const [word, go] of [['끝', () => t.close()], ['마지막', () => t.close()], ['마지막', () => t.open('/나.txt')]]) {
      await t.fresh();
      await t.hangul(word);
      assert.strictEqual((await t.state()).label, '고침');
      await go();
      assert.strictEqual((await t.state()).files[A], '가 글.' + word);
    }
  },
  async '조합 중에 멈추면 조합을 그대로 두고 저장한다'(t) {
    await t.type(' ');
    await t.hangul('비가');
    await t.commit('가');
    await t.type(' ');
    await t.hangul('왔다');
    await t.page.waitForFunction(() => window.__app.files['/가.txt'] === '가 글. 비가 왔다', null, { timeout: 8000 });
    let s = await t.state();
    assert.deepStrictEqual([s.label, s.composing, s.mirror], ['저장됨', true, '가 글. 비가 왔다']);
    assert.strictEqual(await t.killed(), '가 글. 비가 왔다');
    // 조합을 이어 마쳐도 사본이 화면과 같다(다시 맞춘 적 없이)
    await t.commit('다');
    await t.hangul('고');
    await t.commit('고');
    await t.type('.');
    await t.page.waitForTimeout(1600);
    s = await t.state();
    assert.deepStrictEqual([s.doc, s.mirror, s.resyncs], ['가 글. 비가 왔다고.', '가 글. 비가 왔다고.', 0]);
    assert.strictEqual(await t.killed(), s.doc);
  },
  async '저장 글쇠는 조합 중에도, 물음 칸에서도 듣는다'(t) {
    await t.hangul('저장');
    await t.page.keyboard.press('Control+s');
    await t.page.waitForFunction(() => window.__app.files['/가.txt'] === '가 글.저장', null, { timeout: 2000 });
    await t.fresh();
    await t.type(' y.');
    await t.page.click('#tab-talk');
    await t.page.click('#question');
    await t.page.keyboard.press('Control+s');
    await t.page.waitForFunction(() => window.__app.files['/가.txt'] === '가 글. y.', null, { timeout: 2000 });
  },
  async '다른 창으로 가면 저장한다'(t) {
    await t.type(' 터미널로.');
    await t.page.evaluate(() => window.dispatchEvent(new Event('blur')));
    await t.page.waitForFunction(() => window.__app.files['/가.txt'] === '가 글. 터미널로.', null, { timeout: 2000 });
  },
  async '느린 기록과 저장 사이에 친 글이 사본에 두 번 들어가지 않는다'(t) {
    await t.set({ delay: 400 });
    await t.type(' 가');
    const saving = t.page.evaluate(() => window.yeobaek.save());
    await t.page.waitForTimeout(100);
    await t.type('나');
    await saving;
    await t.type('다');
    await t.set({ delay: 0 });
    await t.page.waitForTimeout(2000);
    const s = await t.state();
    assert.deepStrictEqual([s.doc, s.mirror, s.recorded, s.resyncs], ['가 글. 가나다', '가 글. 가나다', ' 가나다', 0]);
  },
  async '사본이 어긋나 맞추는 사이에 친 글도 한 번만 들어간다'(t) {
    await t.set({ delay: 400, oos: true });
    await t.type(' 가');
    await t.page.waitForFunction(() => window.__calls.some((c) => c.cmd === 'record_edits' && c.args.edits.length));
    await t.type('나');
    await t.page.waitForFunction(() => window.__app.resyncs > 0);
    await t.set({ delay: 0 });
    await t.page.waitForTimeout(1500);
    const s = await t.state();
    assert.deepStrictEqual([s.mirror, s.recorded, s.resyncs], ['가 글. 가나', ' 가나', 1]);
  },
  async '기록이 실패해도 글은 저장하고, 기록이 되살아나면 사본이 화면과 같다'(t) {
    await t.set({ recordFails: true });
    await t.type(' 가');
    await t.page.evaluate(() => window.yeobaek.save());
    let s = await t.state();
    assert.deepStrictEqual([s.files[A], s.label], ['가 글. 가', '저장됨']);
    await t.set({ recordFails: false });
    await t.type('나');
    await t.page.waitForTimeout(2200);
    s = await t.state();
    assert.deepStrictEqual([s.mirror, s.oos], ['가 글. 가나', false]);
  },
  async '저장이 실패하면 저장될 때까지 보이고, 30초 뒤 스스로 다시 저장한다'(t) {
    await t.set({ saveFails: true });
    await t.type(' 다시.');
    await t.page.waitForFunction(() => document.getElementById('saved').textContent === '저장 못 함', null, { timeout: 8000 });
    // 그사이 수집이 잘 끝나도 알림이 남는다
    await t.page.evaluate(() => window.__emit('collected', { added: 1, error: null }));
    await t.page.waitForTimeout(6500);
    assert.match((await t.state()).notice, /디스크/);
    await t.set({ saveFails: false });
    await t.page.waitForFunction(() => document.getElementById('saved').textContent === '저장됨', null, { timeout: 32000 });
    const s = await t.state();
    assert.deepStrictEqual([s.files[A], s.notice], ['가 글. 다시.', '']);
  },
  async '저장하지 못한 까닭을 밖에서 고치고 돌아오면 바로 저장한다'(t) {
    await t.set({ saveFails: true });
    await t.type(' 돌아옴.');
    await t.page.keyboard.press('Control+s');
    await t.page.waitForFunction(() => document.getElementById('saved').textContent === '저장 못 함');
    assert.match(await t.page.getAttribute('#notice', 'title'), /디스크/);
    await t.set({ saveFails: false });
    await t.page.evaluate(() => window.dispatchEvent(new Event('focus')));
    await t.page.waitForFunction(() => window.__app.files['/가.txt'] === '가 글. 돌아옴.', null, { timeout: 2000 });
  },
  async '쉬지 않고 써도 30초에 한 번 저장한다'(t) {
    const end = Date.now() + 33000;
    for (let n = 0; Date.now() < end; n++) {
      await t.type(`w${n} `);
      await t.page.waitForTimeout(1500);
    }
    const saves = await t.page.evaluate(() => window.__calls.filter((c) => c.cmd === 'save_doc').length);
    assert.strictEqual(saves, 1);
  },
  async '글을 열면 쓰던 자리로, 처음이면 글 끝으로 간다'(t) {
    await t.open('/나.txt');
    await t.type(' 이어서.');
    await t.page.keyboard.press('Home');
    await t.open(A);
    await t.type(' 여기도.');
    await t.open('/나.txt');
    await t.type('앞에.');
    const s = await t.state();
    assert.deepStrictEqual([s.files[A], s.doc], ['가 글. 여기도.', '앞에.나 글. 이어서.']);
  },
  async '동기화 폴더의 글은 서재의 사본을 열고, 그만두면 쓰던 글에 남는다'(t) {
    await t.type(' 쓰던.');
    await t.page.evaluate(() => (window.__place = () => null));
    await t.open('/구름/나.txt');
    let s = await t.state();
    assert.deepStrictEqual([s.path, s.doc, s.files[A], s.notice], [A, '가 글. 쓰던.', '가 글. 쓰던.', '']);
    await t.type(' 더.');
    await t.page.evaluate(() => (window.__place = () => '/나.txt'));
    await t.open('/구름/나.txt');
    s = await t.state();
    assert.deepStrictEqual([s.path, s.doc], ['/나.txt', '나 글.']);
    assert.strictEqual(await t.page.textContent('#title'), '/나.txt');
  },
  async '밖에서 고친 글을 옛 판으로 남겼다고 알린다'(t) {
    await t.set({ notice: '앱 밖에서 고친 글을 덮었습니다. 덮기 전 글: .yeobaek/판/본문' });
    await t.type(' x.');
    await t.page.keyboard.press('Control+s');
    await t.page.waitForFunction(() => document.getElementById('notice').textContent.includes('밖에서'), null, { timeout: 2000 });
  },
};

async function run(name) {
  const { browser, page } = await start({ height: 800 });
  try {
    await page.addInitScript(fakeApp);
    const cdp = await page.context().newCDPSession(page);
    const t = {
      page,
      type: (s) => page.keyboard.type(s),
      open: (p) => page.evaluate((p) => window.yeobaek.openPath(p), p),
      set: (o) => page.evaluate((o) => void Object.assign(window.__app, o), o),
      commit: (text) => cdp.send('Input.insertText', { text }),
      /** 두벌식처럼: 다음 글자를 시작하며 앞 글자를 확정한다. 마지막 글자는 조합 중으로 남는다 */
      async hangul(word) {
        const cs = [...word];
        for (let i = 0; i < cs.length; i++) {
          const both = i > 0 ? [t.commit(cs[i - 1])] : [];
          both.push(cdp.send('Input.imeSetComposition', { text: cs[i], selectionStart: 1, selectionEnd: 1 }));
          await Promise.all(both);
          await page.waitForTimeout(60);
        }
      },
      killed: () => page.evaluate(() => window.__killed()),
      async close() {
        await page.evaluate(() => { window.__calls.length = 0; window.__close(); });
        await page.waitForFunction(() => window.__calls.some((c) => c.cmd === 'close_now' || c.cmd === 'close_cancel'), null, { timeout: 5000 });
      },
      state: () =>
        page.evaluate(() => {
          const text = (id) => document.getElementById(id).textContent;
          const { view } = window.yeobaek;
          return { ...window.__app, label: text('saved'), notice: text('notice'), doc: view.state.doc.toString(), composing: view.composing, asked: window.__calls.filter((c) => c.cmd === 'ask_unsaved').length };
        }),
      async fresh() {
        await page.goto('/');
        await page.waitForFunction(() => window.yeobaek);
        await t.open(A);
      },
    };
    await t.fresh();
    await tests[name](t);
    return null;
  } catch (e) {
    return `${name}: ${e.message}`;
  } finally {
    await browser.close();
  }
}

(async () => {
  const names = Object.keys(tests).filter((n) => !process.argv[2] || n.includes(process.argv[2]));
  // 기다리는 시간이 대부분이라 넷씩 함께 돌린다
  const failed = [];
  await Promise.all([0, 1, 2, 3].map(async () => { while (names.length) { const e = await run(names.shift()); if (e) failed.push(e); } }));
  if (failed.length) { console.error(failed.join('\n\n')); process.exit(1); }
  console.log(process.exitCode ? '화면 오류' : 'ALL OK');
})().catch((e) => { console.error(e); process.exit(1); });
