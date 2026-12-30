// 옆 칸 시험: 타이핑 중에는 옆의 두 칸(추천 글, 정보) DOM이 한 번도 바뀌지 않고, 멈춘 뒤 한 번에 바뀌는지 본다.
// 목적 고치기(글 종류를 바꿔도 쓴 칸 유지, 종류와 칸 모양이 함께 저장, 직접 적기)도 본다. Tauri 백엔드는 가짜다.
// 실행: ui에서 `npm run dev`를 띄운 뒤 `node e2e/panel.cjs [스크린샷 경로]`.
const assert = require('assert');
const { start, unfold } = require('./lib/app.cjs');

const LAYOUTS = {
  paper: ['글 종류', '하고 싶은 말', '읽을 사람', '독자에게 바라는 것', '다루지 않을 내용', '분량과 마감', '아직 고민 중인 것', '연구 질문', '기여'],
  essay: ['글 종류', '하고 싶은 말', '읽을 사람', '독자에게 바라는 것', '다루지 않을 내용', '분량과 마감', '아직 고민 중인 것', '쓰게 된 계기', '남기고 싶은 느낌'],
};

(async () => {
  const { browser, page } = await start({ height: 800 });
  await page.addInitScript((layouts) => {
    const now = (typed, focus) => ({
      focus,
      hesitations: typed ? [{ at_ms: 1, deleted: '아마도 거의 확실히', sentence: '위치 인코딩이 원인이다.' }] : [],
      purpose: { has_topic: true, covered: ['인코딩'], missing: ['문맥', '손실'], avoided: [] },
      today: { typed, doc_chars: 40 + typed },
      next: { weight: typed ? 4.5 : 0, threshold: 5, waiting_on: ['weight', 'text'], hold: window.__hold ?? null },
    });
    const purpose = (version, fields) => ({ kind: 'paper', fields, version, layouts });
    window.__fake.install(async (cmd, args) => {
      if (cmd === 'open_doc')
        return window.__fake.opened(args, { text: '서론.', purpose: purpose(0, layouts.paper.map((n) => [n, ''])), now: now(0, []) });
      if (cmd === 'record_edits' && args.idle && window.__during) window.__emit('collected', window.__during);
      if (cmd === 'record_edits')
        return { weight: 1, signals: 0, out_of_sync: false, now: args.idle ? now(32, ['모델', '인코딩', '위치', '아래']) : null, cards: args.idle ? [] : null };
      if (cmd === 'save_purpose')
        return {
          purpose: { ...purpose(1, args.fields), kind: args.kind },
          status: { weight: 5, signals: 1, out_of_sync: false, now: now(32, ['모델']) },
        };
      return { weight: 0, signals: 0, out_of_sync: false, now: null };
    });
  }, LAYOUTS);

  await page.goto('/');
  await page.evaluate(() => window.yeobaek.openPath('/서재/글/첫 글/본문.txt'));
  assert.match(await page.textContent('#now'), /아직 없음/);
  assert.strictEqual(await page.$('#now .web-search'), null, '주제가 없으면 검색 단추도 없다');

  // 1) 타이핑 중에는 패널이 한 번도 바뀌지 않는다(1초마다 편집은 앱으로 간다)
  await page.evaluate(() => {
    window.__mutations = 0;
    const seen = new MutationObserver((m) => (window.__mutations += m.length));
    for (const id of ['suggest-panel', 'panel'])
      seen.observe(document.getElementById(id), { subtree: true, childList: true, characterData: true, attributes: true });
  });
  await page.click('.cm-content');
  await page.keyboard.press('Control+End');
  for (let i = 0; i < 4; i++) await page.keyboard.type(' 모델은 위치 인코딩을 쓴다.', { delay: 60 });
  const sentWhileTyping = await page.evaluate(() => window.__calls.filter((c) => c.cmd === 'record_edits').length);
  assert.ok(sentWhileTyping >= 2, `타이핑 중에도 편집은 보낸다 (${sentWhileTyping})`);
  assert.strictEqual(await page.evaluate(() => window.__mutations), 0, '타이핑 중 옆 칸이 바뀌었다');
  assert.ok(
    await page.evaluate(() => window.__calls.filter((c) => c.cmd === 'record_edits').every((c) => c.args.idle === false)),
    '타이핑 중에는 idle 요청이 없다',
  );

  // 2) 멈추고 4초 뒤 한 번에 바뀐다
  await page.waitForTimeout(5200);
  assert.ok((await page.evaluate(() => window.__mutations)) > 0, '멈춘 뒤 패널이 바뀌어야 한다');
  const nowText = await page.textContent('#now');
  assert.match(nowText, /모델 · 인코딩 · 위치 · 아래/);
  assert.match(nowText, /아마도 거의 확실히/);
  assert.match(nowText, /32자\(본문 전체/);
  assert.match(nowText, /낱말 3개 가운데 1개를 썼습니다/);

  // 2-1) 초점의 앞 낱말 셋으로 브라우저에서 검색한다. 누를 때만 간다
  const asked = () => page.evaluate(() => window.__calls.filter((c) => c.cmd === 'search_web').map((c) => c.args.words));
  assert.deepStrictEqual(await asked(), []);
  await unfold(page, 'now-section');
  await page.click('#now .web-search');
  assert.deepStrictEqual(await asked(), ['모델 인코딩 위치']);

  // 3) 목적 고치기: 칸 채우기 → 소설로 바꿨다 논문으로 돌아와도 값 유지 → 저장. 종류 칸이 없던 예전 논문은 논문이 골라져 있다
  await unfold(page, 'purpose-section');
  await page.click('#purpose-edit');
  const on = () => page.$$eval('[data-genre].on', (bs) => bs.map((b) => b.textContent));
  assert.deepStrictEqual(await page.$$eval('[data-genre]', (bs) => bs.map((b) => b.textContent)), ['논문', '블로그', '소설', '그 밖의 글']);
  assert.deepStrictEqual(await on(), ['논문']);
  assert.strictEqual(await page.isVisible('[data-field="글 종류"]'), false, '종류는 단추로만 고른다');
  await page.fill('textarea[data-field="하고 싶은 말"]', '앞부분 손실은 위치 인코딩 탓이다');
  await page.fill('textarea[data-field="연구 질문"]', '왜 앞부분을 놓치나?');
  await page.click('[data-genre="소설"]');
  assert.ok(await page.$('textarea[data-field="쓰게 된 계기"]'), '글 양식 칸');
  assert.strictEqual(await page.inputValue('textarea[data-field="연구 질문"]'), '왜 앞부분을 놓치나?', '글로 바꿔도 연구 질문 유지');
  await page.click('[data-genre="논문"]');
  assert.strictEqual(await page.inputValue('textarea[data-field="하고 싶은 말"]'), '앞부분 손실은 위치 인코딩 탓이다');
  await page.click('.purpose-form button[type="submit"]');
  await page.waitForTimeout(200);
  const saved = await page.evaluate(() => window.__calls.find((c) => c.cmd === 'save_purpose').args);
  assert.strictEqual(saved.kind, 'paper');
  assert.deepStrictEqual(saved.fields.find(([k]) => k === '글 종류'), ['글 종류', '논문']);
  assert.ok(saved.fields.some(([k, v]) => k === '연구 질문' && v === '왜 앞부분을 놓치나?'));
  const purposeText = await page.textContent('#purpose');
  assert.match(purposeText, /앞부분 손실은 위치 인코딩 탓이다/);
  assert.match(purposeText, /버전 1/);

  // 3-1) 그 밖의 글: 직접 적는다. 단추를 오가도 적은 말이 남고, 다시 열면 그대로 보인다
  await page.click('#purpose-edit');
  await page.click('[data-genre=""]');
  await page.fill('input[data-field="글 종류"]', '여행기');
  await page.click('[data-genre="블로그"]');
  await page.click('[data-genre=""]');
  await page.click('.purpose-form button[type="submit"]');
  await page.waitForTimeout(200);
  const trip = await page.evaluate(() => window.__calls.filter((c) => c.cmd === 'save_purpose').at(-1).args);
  assert.deepStrictEqual([trip.kind, trip.fields.find(([k]) => k === '글 종류')[1]], ['essay', '여행기']);
  assert.match(await page.textContent('#purpose'), /글 종류여행기/);
  await page.click('#purpose-edit');
  assert.deepStrictEqual(await on(), ['그 밖의 글']);
  assert.strictEqual(await page.inputValue('input[data-field="글 종류"]'), '여행기');
  if (process.argv[3]) await page.screenshot({ path: process.argv[3] });
  await page.click('.purpose-form >> text=취소');

  // 4) 글 내용은 HTML로 해석되지 않는다
  await page.click('#purpose-edit');
  await page.fill('textarea[data-field="읽을 사람"]', '<img src=x onerror="window.__xss=1">');
  await page.click('.purpose-form button[type="submit"]');
  await page.waitForTimeout(200);
  assert.strictEqual(await page.evaluate(() => window.__xss), undefined);

  // 5) "자료 찾기": 찾는 중, 쉬는 까닭, 지난 결과를 말한다
  const DOC = '/서재/글/첫 글/본문.txt';
  const next = () => page.evaluate(() => [...document.querySelectorAll('#now dt')].find((d) => d.textContent === '자료 찾기').nextElementSibling.textContent);
  const pause = async (hold, during) => {
    await page.evaluate(([hold, during]) => Object.assign(window, { __hold: hold, __during: during }), [hold, during]);
    await page.click('.cm-content');
    await page.keyboard.type('다');
    await page.waitForTimeout(5300);
  };
  const emit = (note) => page.evaluate((n) => window.__emit('collected', n), { added: 0, error: null, hold: null, path: DOC, ...note });
  assert.match(await next(), /^글을 조금 더 쓰면 찾습니다$/);
  await pause('busy');
  assert.match(await next(), /자료를 찾는 중입니다/);
  await emit({ added: 2 });
  await page.waitForTimeout(100);
  assert.match(await next(), /자료 2개를 더했습니다/);
  assert.doesNotMatch(await next(), /찾는 중/);
  await emit({});
  await page.waitForTimeout(100);
  assert.match(await next(), /새로 더할 자료가 없었습니다/);
  await emit({ dropped: [['quote', 2], ['known', 1]] });
  await page.waitForTimeout(100);
  assert.match(await next(), /새로 더할 자료가 없었습니다\. 찾은 것 가운데 3개는 뺐습니다\(원문에서 구절을 찾지 못함 2, 이미 모은 자료 1\)$/);
  if (process.argv[2]) await page.locator('#now').screenshot({ path: process.argv[2].replace('.png', '-now.png') });
  await emit({ added: 1, dropped: [['format', 1]] });
  await page.waitForTimeout(100);
  assert.match(await next(), /자료 1개를 더했습니다\. 찾은 것 가운데 1개는 뺐습니다\(읽을 수 없는 형식\(PDF 등\)\)$/);
  await emit({});
  await page.waitForTimeout(100);
  await emit({ added: 3, path: null });
  await emit({ added: 3, path: '/서재/글/다른 글/본문.txt', hold: 'over_budget' });
  await page.waitForTimeout(100);
  assert.match(await next(), /오늘 자동으로 찾을 양을 다 썼습니다/);
  assert.match(await next(), /새로 더할 자료가 없었습니다/, '다른 글과 새 글의 결과는 말하지 않는다');
  await emit({ error: '자동 수집: 로그인이 풀렸습니다', hold: 'stopped: 로그인이 풀렸습니다' });
  await page.waitForTimeout(100);
  assert.match(await next(), /멈춤: 로그인이 풀렸습니다$/);
  // 바로 실패하면 알림이 기록의 답보다 먼저 온다. "찾는 중"에 머물지 않는다
  await pause('busy', { added: 0, error: '자동 수집: 연결 실패', hold: null, path: DOC });
  assert.match(await next(), /지난번에는 자료를 찾지 못했습니다. 연결 실패/);
  assert.doesNotMatch(await next(), /찾는 중/);

  if (process.argv[2]) await page.screenshot({ path: process.argv[2] });
  await browser.close();
  console.log('ALL OK');
})().catch((e) => { console.error(e); process.exit(1); });
