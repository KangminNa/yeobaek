// 패널 시험: 타이핑 중에는 패널 DOM이 한 번도 바뀌지 않고, 멈춘 뒤 한 번에 바뀌는지 본다.
// 목적 고치기(논문 ↔ 글 전환에도 쓴 칸 유지, 저장)도 본다. Tauri 백엔드는 가짜다.
// 실행: ui에서 `npm run dev`를 띄운 뒤 `node e2e/panel.cjs [스크린샷 경로]`.
const { chromium } = require('playwright');
const assert = require('assert');

const LAYOUTS = {
  paper: ['누가 읽나', '읽고 나서 무엇을', '한 문장으로', '다루지 않을 것', '분량·마감·제출처', '아직 확신 없는 것', '연구 질문', '기여'],
  essay: ['누가 읽나', '읽고 나서 무엇을', '한 문장으로', '다루지 않을 것', '분량·마감·제출처', '아직 확신 없는 것', '계기', '독자가 느낄 것'],
};

(async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
  page.on('pageerror', (e) => console.log('PAGE ERROR', e.message));
  await page.addInitScript((layouts) => {
    window.__calls = [];
    const now = (typed, focus) => ({
      focus,
      hesitations: typed ? [{ at_ms: 1, deleted: '아마도 거의 확실히', sentence: '위치 인코딩이 원인이다.' }] : [],
      purpose: { has_topic: true, covered: ['인코딩'], missing: ['문맥', '손실'], avoided: [] },
      today: { typed, doc_chars: 40 + typed },
      next: { weight: typed ? 4.5 : 0, threshold: 5, waiting_on: ['weight'] },
    });
    const purpose = (version, fields) => ({ kind: 'paper', fields, version, layouts });
    let id = 0;
    window.__TAURI_INTERNALS__ = {
      transformCallback: () => ++id,
      invoke: async (cmd, args) => {
        window.__calls.push({ cmd, args: JSON.parse(JSON.stringify(args ?? {})) });
        if (cmd === 'initial_path') return null;
        if (cmd === 'open_doc')
          return {
            review: { on: false, claims: [], waiting: 0 }, predictions: { open: [], hits: 0, missed: 0, recent: [] }, blocks: [], path: args.path,
            text: '서론.',
            purpose: purpose(0, layouts.paper.map((n) => [n, ''])),
            now: now(0, []),
            cards: [],
            chat: { turns: [], previous: null, context: [] },
          };
        if (cmd === 'record_edits')
          return { weight: 1, signals: 0, out_of_sync: false, now: args.idle ? now(32, ['모델', '인코딩']) : null, cards: args.idle ? [] : null };
        if (cmd === 'save_purpose')
          return {
            purpose: { ...purpose(1, args.fields), kind: args.kind },
            status: { weight: 5, signals: 1, out_of_sync: false, now: now(32, ['모델']) },
          };
        return { weight: 0, signals: 0, out_of_sync: false, now: null };
      },
    };
  }, LAYOUTS);

  await page.goto('http://localhost:1420');
  await page.evaluate(() => window.yeobaek.openPath('/서재/글/첫 글/본문.txt'));
  assert.match(await page.textContent('#now'), /아직 없음/);

  // 1) 타이핑 중에는 패널이 한 번도 바뀌지 않는다(1초마다 편집은 앱으로 간다)
  await page.evaluate(() => {
    window.__mutations = 0;
    new MutationObserver((m) => (window.__mutations += m.length)).observe(document.getElementById('panel'), {
      subtree: true, childList: true, characterData: true, attributes: true,
    });
  });
  await page.click('.cm-content');
  await page.keyboard.press('Control+End');
  for (let i = 0; i < 4; i++) await page.keyboard.type(' 모델은 위치 인코딩을 쓴다.', { delay: 60 });
  const sentWhileTyping = await page.evaluate(() => window.__calls.filter((c) => c.cmd === 'record_edits').length);
  assert.ok(sentWhileTyping >= 2, `타이핑 중에도 편집은 보낸다 (${sentWhileTyping})`);
  assert.strictEqual(await page.evaluate(() => window.__mutations), 0, '타이핑 중 패널이 바뀌었다');
  assert.ok(
    await page.evaluate(() => window.__calls.filter((c) => c.cmd === 'record_edits').every((c) => c.args.idle === false)),
    '타이핑 중에는 idle 요청이 없다',
  );

  // 2) 멈추고 4초 뒤 한 번에 바뀐다
  await page.waitForTimeout(5200);
  assert.ok((await page.evaluate(() => window.__mutations)) > 0, '멈춘 뒤 패널이 바뀌어야 한다');
  const nowText = await page.textContent('#now');
  assert.match(nowText, /모델 · 인코딩/);
  assert.match(nowText, /아마도 거의 확실히/);
  assert.match(nowText, /32자 씀/);
  assert.match(nowText, /목적 낱말 1\/3 나옴/);

  // 3) 목적 고치기: 칸 채우기 → 글로 바꿨다 논문으로 돌아와도 값 유지 → 저장
  await page.click('#purpose-edit');
  await page.fill('textarea[data-field="한 문장으로"]', '앞부분 손실은 위치 인코딩 탓이다');
  await page.fill('textarea[data-field="연구 질문"]', '왜 앞부분을 놓치나?');
  await page.click('[data-kind="essay"]');
  assert.ok(await page.$('textarea[data-field="계기"]'), '글 양식 칸');
  assert.strictEqual(await page.inputValue('textarea[data-field="연구 질문"]'), '왜 앞부분을 놓치나?', '글로 바꿔도 연구 질문 유지');
  await page.click('[data-kind="paper"]');
  assert.strictEqual(await page.inputValue('textarea[data-field="한 문장으로"]'), '앞부분 손실은 위치 인코딩 탓이다');
  await page.click('.purpose-form button[type="submit"]');
  await page.waitForTimeout(200);
  const saved = await page.evaluate(() => window.__calls.find((c) => c.cmd === 'save_purpose').args);
  assert.strictEqual(saved.kind, 'paper');
  assert.ok(saved.fields.some(([k, v]) => k === '연구 질문' && v === '왜 앞부분을 놓치나?'));
  const purposeText = await page.textContent('#purpose');
  assert.match(purposeText, /앞부분 손실은 위치 인코딩 탓이다/);
  assert.match(purposeText, /버전 1/);

  // 4) 글 내용은 HTML로 해석되지 않는다
  await page.click('#purpose-edit');
  await page.fill('textarea[data-field="누가 읽나"]', '<img src=x onerror="window.__xss=1">');
  await page.click('.purpose-form button[type="submit"]');
  await page.waitForTimeout(200);
  assert.strictEqual(await page.evaluate(() => window.__xss), undefined);

  if (process.argv[2]) await page.screenshot({ path: process.argv[2] });
  await browser.close();
  console.log('ALL OK');
})().catch((e) => { console.error(e); process.exit(1); });
