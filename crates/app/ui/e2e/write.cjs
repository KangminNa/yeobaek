// AI 쓰기 시험: 빈 줄에서 Space를 누르면 그 자리에 칸이 열리고, 미리보기는 넣기 전까지 본문에 들어가지 않는다.
// 칸이 빈 채로 Space를 또 누르면 칸을 닫고 공백을 넣는다. Mod-J, 선택 위 "AI" 버튼으로도 부른다.
// "웹에서 찾기"는 research로 실리고 기억된다. 확인한 출처 수와 뺀 수를 보여주고 모은 것을 다시 그린다.
// 넣기는 ai_write 편집(요청 번호 포함)으로 기록된다. 이어서 고치기는 앞 미리보기 번호를 싣고, "다시"는 같은 요청을 다시 보낸다.
// 글을 선택하고 AI 버튼(또는 /)을 누르면 고치는 칸이 열린다. 그사이 선택한 글이 바뀌었으면 넣지 않는다. Esc는 아무것도 넣지 않는다.
// 칸이 열린 동안 맥락 문단이 본문에 표시된다. 미리보기 글은 HTML이 아니다.
// Tauri 백엔드는 가짜다. 실행: ui에서 `npm run dev`를 띄운 뒤 `node e2e/write.cjs [스크린샷 경로]`.
const { chromium } = require('playwright');
const assert = require('assert');

const DOC = '첫 문단.\n\n둘째 문단.';

(async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  page.on('pageerror', (e) => console.log('PAGE ERROR', e.message));
  await page.addInitScript((doc) => {
    window.__calls = [];
    window.__release = [];
    let made = 0;
    const cbs = {};
    let id = 0;
    const now = { focus: [], hesitations: [], purpose: { has_topic: false, covered: [], missing: [], avoided: [] }, today: { typed: 0, doc_chars: 3 }, next: { weight: 0, threshold: 5, waiting_on: ['weight'] } };
    localStorage.removeItem('yeobaek.research');
    window.__TAURI_INTERNALS__ = {
      transformCallback: (cb) => ((cbs[++id] = cb), id),
      invoke: async (cmd, args) => {
        window.__calls.push({ cmd, args: JSON.parse(JSON.stringify(args ?? {})) });
        if (cmd === 'initial_path') return null;
        if (cmd === 'plugin:event|listen') return 1;
        if (cmd === 'open_doc')
          return { review: { on: false, claims: [], waiting: 0 }, predictions: { open: [], hits: 0, missed: 0, recent: [] }, blocks: [], path: args.path, text: doc, now, cards: [], chat: { turns: [], previous: null, context: [] }, purpose: { kind: 'paper', fields: [], version: 0, layouts: { paper: [], essay: [] } } };
        if (cmd === 'write_context') {
          const items = [{ key: 'purpose', label: '목적', fixed: true }];
          if (args.selection) items.push({ key: 'selection', label: '선택한 글', fixed: true, ranges: [args.selection] });
          items.push({ key: 'near', label: '쓰는 곳 문단 2', fixed: false, ranges: [[0, 5], [7, 13]] });
          return items;
        }
        if (cmd === 'make') {
          await new Promise((r) => window.__release.push(r));
          made += 1;
          if (args.research)
            return { id: 100 + made, text: `찾아 쓴 ${made}[1] [확인 필요]\n\n[1] 자료, https://example.org/a`, error: null, model: 'mock/echo', sources: [{ title: '자료', locator: 'https://example.org/a', quote: '구절' }], dropped: 1 };
          return { id: 100 + made, text: `미리보기 ${made} <img src=x onerror="window.__xss=1">`, error: null, model: 'mock/echo', sources: [], dropped: 0 };
        }
        if (cmd === 'list_cards') {
          window.__cardsAsked = (window.__cardsAsked ?? 0) + 1;
          return [];
        }
        return { weight: 0, signals: 0, out_of_sync: false, now: null, cards: null };
      },
    };
  }, DOC);

  await page.goto('http://localhost:1420');
  await page.evaluate(() => window.yeobaek.openPath('/서재/글/첫 글/본문.txt'));
  const calls = (cmd) => page.evaluate((cmd) => window.__calls.filter((c) => c.cmd === cmd), cmd);
  const doc = () => page.evaluate(() => window.yeobaek.view.state.doc.toString());
  const marked = () => page.$$eval('.cm-context-line', (ls) => ls.map((l) => l.textContent));
  const release = async () => {
    await page.waitForFunction(() => window.__release.length > 0);
    await page.evaluate(() => window.__release.shift()());
    await page.waitForTimeout(150);
  };
  const recorded = async () => {
    await page.evaluate(() => window.yeobaek.flush(null));
    return (await calls('record_edits')).flatMap((c) => c.args.edits);
  };

  // 0) 글이 있는 줄의 Space는 그냥 공백이다
  await page.click('.cm-content');
  await page.keyboard.press('Control+End');
  await page.keyboard.press('Space');
  assert.strictEqual(await page.isVisible('#write'), false);
  await page.keyboard.press('Backspace');

  // 1) 문단 끝에서 빈 줄을 만들고 Space: 칸이 열린다. 웹에서 찾기는 처음엔 켜져 있다 → 이 시험에선 끈다
  await page.keyboard.press('Enter');
  await page.keyboard.press('Enter');
  await page.keyboard.press('Space');
  await page.waitForTimeout(150);
  assert.strictEqual(await page.isVisible('#write'), true, '칸이 열린다');
  assert.strictEqual(await doc(), DOC + '\n\n', 'Space 글자는 들어가지 않는다');
  assert.strictEqual(await page.getAttribute('#write .web', 'aria-pressed'), 'true');
  await page.click('#write .web');
  assert.strictEqual(await page.getAttribute('#write .web', 'aria-pressed'), 'false');
  assert.strictEqual((await calls('write_context')).at(-1).args.cursor, DOC.length + 2);
  assert.deepStrictEqual(await marked(), ['첫 문단.', '둘째 문단.'], '맥락 문단 표시');
  assert.strictEqual(await page.evaluate(() => document.activeElement === document.querySelector('#write textarea')), true);

  // 2) 요청 → 기다리는 동안 "…" → 미리보기. 본문은 그대로
  await page.keyboard.type('<b>다음 문단</b>', { delay: 10 });
  await page.keyboard.press('Enter');
  await page.waitForTimeout(100);
  assert.strictEqual(await page.textContent('.write-preview'), '쓰는 중…');
  await release();
  const sent = (await calls('make')).at(-1).args;
  assert.strictEqual(sent.instruction, '<b>다음 문단</b>');
  assert.strictEqual(sent.previous, null);
  assert.strictEqual(sent.selection, null);
  assert.strictEqual(sent.research, false);
  assert.strictEqual(await page.isVisible('.write-sources'), false, '찾지 않았으면 출처 줄이 없다');
  assert.match(await page.textContent('.write-preview'), /미리보기 1 <img/);
  assert.strictEqual(await page.$('.write-preview img'), null, '미리보기는 HTML이 아니다');
  assert.strictEqual(await page.evaluate(() => window.__xss), undefined);
  assert.strictEqual(await doc(), DOC + '\n\n', '넣기 전에는 본문에 들어가지 않는다');

  // 3) 이어서 고치기: 앞 미리보기 번호를 싣는다. "다시"는 같은 요청을 다시
  await page.keyboard.type('더 짧게', { delay: 10 });
  await page.keyboard.press('Enter');
  await release();
  assert.deepStrictEqual(
    ((a) => [a.instruction, a.previous])((await calls('make')).at(-1).args),
    ['더 짧게', 101],
  );
  await page.click('.write-actions >> text=다시');
  await release();
  assert.deepStrictEqual(((a) => [a.instruction, a.previous])((await calls('make')).at(-1).args), ['더 짧게', 101]);
  assert.match(await page.textContent('.write-preview'), /미리보기 3/);
  if (process.argv[2]) await page.screenshot({ path: process.argv[2] });

  // 4) 넣기: ai_write 편집에 요청 번호가 실린다. 칸이 닫히고 표시가 꺼진다
  await page.click('.write-actions >> text=넣기');
  const text3 = '미리보기 3 <img src=x onerror="window.__xss=1">';
  assert.strictEqual(await doc(), DOC + '\n\n' + text3);
  const ai = (await recorded()).filter((e) => e.via === 'ai_write');
  assert.deepStrictEqual(ai, [{ at_ms: ai[0].at_ms, pos: DOC.length + 2, deleted: '', inserted: text3, via: 'ai_write', make: 103 }]);
  assert.strictEqual(await page.isVisible('#write'), false);
  assert.deepStrictEqual(await marked(), []);

  // 5) 빈 줄에서 Space 두 번은 들여쓰기 공백이다. Mod-J는 커서 자리에 연다. Esc는 아무것도 넣지 않는다
  await page.keyboard.press('Enter');
  const before = await doc();
  await page.keyboard.press('Space');
  assert.strictEqual(await page.isVisible('#write'), true);
  await page.keyboard.press('Space');
  assert.strictEqual(await page.isVisible('#write'), false, '빈 칸에서 Space면 닫는다');
  assert.strictEqual(await doc(), before + ' ', '공백 하나가 들어간다');
  assert.strictEqual(await page.evaluate(() => window.yeobaek.view.hasFocus), true);
  await page.keyboard.type('글', { delay: 10 });
  await page.keyboard.press('Control+j');
  assert.strictEqual(await page.isVisible('#write'), true, 'Mod-J로 연다');
  assert.strictEqual((await calls('write_context')).at(-1).args.cursor, before.length + 2);
  await page.keyboard.press('Escape');
  assert.strictEqual(await page.isVisible('#write'), false);
  assert.strictEqual(await doc(), before + ' 글');

  // 6) 선택하면 AI 버튼이 뜨고, 누르면 고치는 칸. 선택한 글이 맥락에 고정으로 들어간다
  await page.focus('.cm-content');
  await page.evaluate(() => window.yeobaek.view.dispatch({ selection: { anchor: 0, head: 5 } }));
  await page.waitForTimeout(50);
  assert.strictEqual(await page.isVisible('#ask-ai'), true, '선택하면 AI 버튼');
  await page.click('#ask-ai');
  await page.waitForTimeout(150);
  assert.strictEqual(await page.isVisible('#ask-ai'), false, '칸이 열리면 버튼은 숨는다');
  assert.match(await page.textContent('.write-title'), /AI에게 고치기 · 선택한 글 5자/);
  assert.deepStrictEqual((await calls('write_context')).at(-1).args.selection, [0, 5]);
  assert.strictEqual(await page.isDisabled('#write .chip[data-key="selection"]'), true);
  assert.ok((await marked()).includes('첫 문단.'));
  await page.click('#write .quick >> text=다듬기');
  await release();
  assert.deepStrictEqual((await calls('make')).at(-1).args.selection, [0, 5]);
  await page.click('.write-actions >> text=넣기');
  assert.ok((await doc()).startsWith('미리보기 4 <img'), '선택한 글을 바꾼다');
  const ed = (await recorded()).filter((e) => e.via === 'ai_edit');
  assert.deepStrictEqual([ed[0].pos, ed[0].deleted, ed[0].make], [0, '첫 문단.', 104]);

  // 7) 앞에 글이 더해져도 선택한 글을 따라간다. 선택한 글 자체가 바뀌면 넣지 않는다
  await page.evaluate(() => window.yeobaek.view.dispatch({ selection: { anchor: 0, head: 6 } }));
  await page.focus('.cm-content');
  await page.keyboard.press('/');
  await page.click('#write .quick >> text=줄이기');
  await release();
  await page.evaluate(() => window.yeobaek.view.dispatch({ changes: { from: 0, insert: '앞 ' }, userEvent: 'input.type' }));
  await page.evaluate(() => window.yeobaek.view.dispatch({ changes: { from: 4, insert: '끼어듦' }, userEvent: 'input.type' }));
  const changed = await doc();
  await page.click('.write-actions >> text=넣기');
  assert.strictEqual(await doc(), changed, '바뀐 글에는 넣지 않는다');
  await page.waitForTimeout(1300); // 1초마다 도는 기록이 지나가도 알림이 남는다
  assert.match(await page.textContent('#notice'), /그사이 바뀌어/);
  assert.strictEqual(await page.isVisible('#write'), true, '칸은 남는다(다시 선택하거나 버린다)');
  await page.click('.write-actions >> text=버리기');
  assert.strictEqual(await page.isVisible('#write'), false);

  // 8) 웹에서 찾기를 다시 켜고(기억된다) 쓴다: research가 실리고, 출처 수와 뺀 수를 보여주고, 모은 것을 다시 그린다
  await page.focus('.cm-content');
  await page.keyboard.press('Control+End');
  await page.keyboard.press('Enter');
  await page.keyboard.press('Enter');
  await page.keyboard.press('Control+j');
  assert.strictEqual(await page.getAttribute('#write .web', 'aria-pressed'), 'false', '끈 것을 기억한다');
  await page.click('#write .web');
  assert.strictEqual(await page.evaluate(() => localStorage.getItem('yeobaek.research')), 'on');
  const asked = await page.evaluate(() => window.__cardsAsked ?? 0);
  await page.keyboard.type('근거를 찾아 써줘', { delay: 10 });
  await page.keyboard.press('Enter');
  await page.waitForTimeout(100);
  assert.strictEqual(await page.textContent('.write-preview'), '자료를 찾아 쓰는 중…');
  await release();
  assert.strictEqual((await calls('make')).at(-1).args.research, true);
  assert.match(await page.textContent('.write-preview'), /\[1\] 자료, https:\/\/example.org\/a$/);
  assert.strictEqual(await page.textContent('.write-sources'), '출처 1개 확인 · 모은 것에 담았습니다 · 1개는 확인되지 않아 뺐습니다');
  assert.strictEqual(await page.evaluate(() => window.__cardsAsked ?? 0), asked + 1, '모은 것을 다시 그린다');
  if (process.argv[3]) await page.screenshot({ path: process.argv[3] });
  await page.click('.write-actions >> text=넣기');
  assert.ok((await doc()).endsWith('[1] 자료, https://example.org/a'));

  await browser.close();
  console.log('ALL OK');
})().catch((e) => { console.error(e); process.exit(1); });
