// 첫 실행 시험: 서재가 없으면 첫 실행 화면이 뜨고, 서재를 고르기 전에는 닫을 수 없다.
// 키는 저장할 때 한 번만 save_key로 건너가고, 입력칸은 곧바로 비며, 화면(DOM)과 다른 명령 어디에도 남지 않는다.
// 역할별 모델을 바꾸면 바로 저장한다. 동기화 폴더를 고르면 까닭을 보여주고 서재가 정해지지 않는다.
// 지난 대화 가져오기는 서재를 고른 뒤에만 되고 결과를 한 줄로 알린다. 첫 글을 만들면 화면이 닫히고 그 글이 열린다.
// "설정"으로 다시 연다. 서재가 있으면 Esc로 닫는다. 글은 HTML이 아니다.
// Tauri 백엔드는 가짜다. 실행: ui에서 `npm run dev`를 띄운 뒤 `node e2e/setup.cjs [스크린샷 경로]`.
const assert = require('assert');
const { start, menu } = require('./lib/app.cjs');

const KEY = 'sk-ant-api03-SECRETSECRET0123456789';
const OPENAI = 'sk-proj-OPENSECRET0123456789abcdef';

(async () => {
  const { browser, page } = await start();
  await page.addInitScript(() => {
    window.__pick = null;
    const now = { focus: [], hesitations: [], purpose: { has_topic: false, covered: [], missing: [], avoided: [] }, today: { typed: 0, doc_chars: 0 }, next: { weight: 0, threshold: 5, waiting_on: ['weight'] } };
    const v = {
      first_run: true,
      keys: [
        { provider: 'anthropic', name: 'Anthropic', source: 'missing', placeholder: 'sk-ant-…' },
        { provider: 'openai', name: 'OpenAI', source: 'missing', placeholder: 'sk-…' },
        { provider: 'google', name: 'Google', source: 'missing', placeholder: '…' },
      ],
      keychain_error: null,
      models: { chat: 'anthropic/claude-opus-5-5', auto: 'anthropic/claude-opus-5-5', make: 'anthropic/claude-opus-5-5', photo: '' },
      images: [],
      choices: [
        { id: 'anthropic/claude-opus-5-5', label: 'Claude Opus 5.5 · 가장 깊게' },
        { id: 'anthropic/claude-haiku-5-5', label: 'Claude Haiku 5.5 · 가장 빠르고 싸게' },
      ],
      library: null,
      default_library: '/home/me/여백',
      sessions: { found: 3, projects: 2, enabled: false, imported_turns: 0, only_copies: 0 },
      editor: { font: 'serif', size: 20, line_height: 2.2, width: 600 },
    };
    const copy = () => {
      const c = JSON.parse(JSON.stringify(v));
      if (window.__broken) c.config_error = window.__broken;
      if (window.__kept) Object.assign(c, { first_run: false, library: window.__kept });
      if (window.__indexing) delete c.sessions.imported_turns, delete c.sessions.only_copies; // 앱처럼: 색인이 바쁘면 세지 않는다
      return c;
    };
    const { opened } = window.__fake;
    window.__fake.install(async (cmd, args) => {
      if (cmd === 'setup_view') return copy();
      const key = (p) => v.keys.find((k) => k.provider === p);
      if (cmd === 'save_key') {
        if (args.provider === 'anthropic' && !args.key.startsWith('sk-ant-')) throw 'Anthropic API 키는 sk-ant- 로 시작합니다';
        key(args.provider).source = 'keychain';
        return { key: 'keychain', note: null };
      }
      if (cmd === 'delete_key') return ((key(args.provider).source = 'missing'), copy());
      if (cmd === 'model_choices') {
        const on = key('openai').source === 'keychain';
        const extra = on ? [{ id: 'openai/gpt-x', label: 'OpenAI · gpt-x' }] : [];
        return {
          choices: [...v.choices, ...extra, ...(window.__noCli ? [] : [{ id: 'claude-code/default', label: 'Claude Code · 로그인한 계정의 기본 모델' }, { id: 'claude-code/opus', label: 'Claude Code · opus' }])],
          images: on ? [{ id: 'openai/gpt-image-x', label: 'OpenAI · gpt-image-x' }] : [],
          notes: [],
        };
      }
      if (cmd === 'save_models') return ((v.models = args.models), copy());
      if (cmd === 'editor_settings') return { ...v.editor };
      if (cmd === 'save_editor') {
        // 앱처럼: 이상한 글꼴 이름은 거절, 숫자는 범위 안으로
        if (!/^[\p{L}\p{N} _-]{1,60}$/u.test(args.editor.font)) throw '글꼴 이름은 60자 안에서 글자, 숫자, 띄어쓰기, -, _만 쓸 수 있습니다';
        v.editor = { ...args.editor, width: Math.min(1200, Math.max(480, args.editor.width)) };
        return { ...v.editor };
      }
      if (cmd === 'plugin:dialog|open') return window.__pick;
      if (cmd === 'choose_library') {
        if (args.path.includes('Dropbox')) throw 'Dropbox 동기화 폴더라 서재로 쓸 수 없습니다. 동기화되지 않는 폴더를 골라 주세요';
        v.library = args.path;
        v.first_run = false;
        return copy();
      }
      if (cmd === 'import_sessions') {
        v.sessions.enabled = true;
        v.sessions.imported_turns = 120;
        return { sessions: 3, unchanged: 0, turns: 120, redacted: window.__clean ? 0 : 2, failed: [] };
      }
      if (cmd === 'forget_sessions') {
        v.sessions.enabled = false;
        if (window.__stuck) throw '서재 색인을 열지 못했습니다';
        v.sessions.imported_turns = 0;
        return { sessions: 3, turns: 120, left: [], elsewhere: 1, traces: false };
      }
      if (cmd === 'new_doc') {
        if (args.title.includes('<')) throw `제목에 쓸 수 없는 글자가 있습니다: '<'`;
        return `${v.library}/글/${args.title}/본문.txt`;
      }
      if (cmd === 'open_doc') return opened(args, { now });
      return { weight: 0, signals: 0, out_of_sync: false, now: null, cards: null };
    });
  });

  await page.goto('/');
  await page.waitForSelector('#setup:not([hidden])');
  const calls = (cmd) => page.evaluate((cmd) => window.__calls.filter((c) => c.cmd === cmd), cmd);
  const msg = (n) => page.textContent(`.setup-step:nth-of-type(${n}) .setup-msg >> nth=-1`);

  // 1) 첫 실행: 제목, 키 칸에 초점, 서재 전에는 닫을 수 없다. 글은 열지 않는다
  assert.strictEqual(await page.textContent('#setup-title'), '여백 시작하기');
  assert.strictEqual(await page.evaluate(() => document.activeElement.id), 'setup-title');
  assert.strictEqual(await page.isDisabled('.setup-foot button'), true);
  await page.keyboard.press('Escape');
  assert.strictEqual(await page.isVisible('#setup'), true, '서재 전에는 Esc로도 닫지 않는다');
  assert.strictEqual((await calls('initial_path')).length, 0, '첫 실행이면 글을 열지 않는다');
  assert.strictEqual(await page.isDisabled('.setup-step:nth-of-type(3) button'), true, '서재 전에는 가져오기 못 함');
  assert.strictEqual(await page.isDisabled('.setup-step:nth-of-type(5) button'), true, '서재 전에는 글 못 만듦');

  // 1-1) 고른 모델의 키가 없으면 역할마다 말하고, Claude Code가 있으면 단추 하나로 바꾼다(키를 넣으면 사라진다: 2번)
  const noKey = () => page.$$eval('.setup-nokey', (e) => e.map((x) => x.textContent));
  await page.waitForSelector('.setup-need >> text=Claude Code로 바꾸기');
  if (process.argv[2]) await page.screenshot({ path: process.argv[2].replace(/(\.png)?$/, '-need.png') });
  assert.match(await page.textContent('.setup-need'), /^대화, 자동 수집, 써줘에 고른 모델은 API 키가 없어/);
  const lack = 'Anthropic API 키가 없어 쓸 수 없습니다';
  assert.deepStrictEqual(await noKey(), [lack, lack, lack, ''], '고르지 않은 사진은 키가 필요 없다');

  // 1-2) 키 칸은 접혀 있다. Claude Code가 있으면 저절로 펴지 않는다
  assert.strictEqual(await page.isVisible('.setup-key'), false);
  assert.strictEqual(await page.textContent('.setup-keys > summary'), '다른 AI 쓰기: API 키(Anthropic, OpenAI, Google)');
  await page.click('.setup-keys > summary');

  // 2) 키: 틀린 꼴은 까닭을 보여준다. 입력칸은 보낼 때마다 비운다
  const A = '[data-provider=anthropic]';
  const O = '[data-provider=openai]';
  assert.strictEqual(await page.$$eval('.setup-key h3', (h) => h.map((x) => x.textContent).join(',')), 'Anthropic,OpenAI,Google');
  await page.fill(`${A} input[type=password]`, 'sk-proj-wrong');
  await page.press(`${A} input[type=password]`, 'Enter');
  await page.waitForFunction(() => document.querySelector('[data-provider=anthropic] .setup-msg').textContent.includes('sk-ant-'));
  assert.strictEqual(await page.inputValue(`${A} input[type=password]`), '');
  await page.fill(`${A} input[type=password]`, KEY);
  await page.click(`${A} button[type=submit]`);
  await page.waitForFunction(() => document.querySelector('[data-provider=anthropic] .setup-state').textContent.includes('키체인에'));
  assert.strictEqual(await page.inputValue(`${A} input[type=password]`), '', '저장하면 칸을 비운다');
  assert.match(await page.textContent(`${A} .setup-msg`), /키체인에 저장했습니다/);
  assert.strictEqual(await page.isVisible(`${A} >> text=키체인에서 지우기`), true);
  assert.strictEqual(await page.isVisible(`${O} >> text=키체인에서 지우기`), false);
  assert.deepStrictEqual(await noKey(), ['', '', '', '']);
  assert.strictEqual(await page.isVisible('.setup-need'), false, '키를 넣으면 안내가 사라진다');
  // Claude Code는 키 없이 고르는 칸에 나온다(목록은 늦게 온다)
  await page.waitForSelector('select[data-role=chat] option[value="claude-code/default"]', { state: 'attached' });
  assert.strictEqual(await page.$('select option[value="openai/gpt-x"]'), null, 'OpenAI 키가 없으면 그 목록도 없다');

  // 2-1) OpenAI 키: 그 회사 칸에만 들어가고, 넣으면 그 회사 모델이 고르는 칸에 생긴다
  await page.fill(`${O} input[type=password]`, OPENAI);
  await page.click(`${O} button[type=submit]`);
  await page.waitForSelector('select[data-role=make] option[value="openai/gpt-x"]', { state: 'attached' });
  assert.strictEqual((await calls('save_key')).at(-1).args.provider, 'openai');
  assert.match(await page.textContent(`${O} .setup-state`), /키체인에 OpenAI API 키가 있습니다/);
  assert.strictEqual(await page.inputValue(`${O} input[type=password]`), '');

  // 3) 역할별 모델: 바꾸면 바로 저장
  await page.selectOption('select[data-role=auto]', 'anthropic/claude-haiku-5-5');
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === 'save_models'));
  assert.deepStrictEqual((await calls('save_models'))[0].args.models, {
    chat: 'anthropic/claude-opus-5-5',
    auto: 'anthropic/claude-haiku-5-5',
    make: 'anthropic/claude-opus-5-5',
    photo: '',
  });
  // 사진 역할: 그림 모델만, 고르지 않아도 된다
  assert.deepStrictEqual(
    await page.$$eval('select[data-role=photo] option', (os) => os.map((o) => o.value)),
    ['', 'openai/gpt-image-x'],
  );
  assert.strictEqual(await page.$('select[data-role=chat] option[value="openai/gpt-image-x"]'), null);
  await page.selectOption('select[data-role=photo]', 'openai/gpt-image-x');
  await page.waitForFunction(() => window.__calls.filter((c) => c.cmd === 'save_models').length === 2);
  assert.strictEqual((await calls('save_models'))[1].args.models.photo, 'openai/gpt-image-x');

  // 4) 서재: 동기화 폴더는 거부 → 까닭, 닫기 그대로 막힘. 기본 폴더로 정하면 열린다
  assert.strictEqual(await page.textContent('.setup-path'), '/home/me/여백');
  await page.evaluate(() => (window.__pick = '/home/me/Dropbox/여백'));
  await page.click('text=다른 폴더…');
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === 'choose_library'));
  await page.waitForTimeout(50);
  assert.match(await page.textContent('.setup-step:nth-of-type(2) .setup-msg'), /Dropbox\/여백: Dropbox 동기화 폴더라/);
  assert.strictEqual(await page.isDisabled('.setup-foot button'), true);
  assert.strictEqual(await page.textContent('.setup-path'), '/home/me/여백', '거부한 폴더는 후보로 남기지 않는다');
  await page.click('text=이 폴더로');
  await page.waitForFunction(() => !document.querySelector('.setup-foot button').disabled);
  assert.strictEqual((await calls('choose_library')).at(-1).args.path, '/home/me/여백');
  assert.match(await page.textContent('.setup-step:nth-of-type(2) .setup-msg'), /서재로 씁니다/);

  // 5) 지난 대화 가져오기(선택)
  assert.match(await page.textContent('.setup-step:nth-of-type(3) .setup-state'), /지우지만 놓칠 수 있습니다/);
  assert.match(await page.textContent('.setup-step:nth-of-type(3) .setup-state'), /대화 3개\(이 컴퓨터의 모든 프로젝트 2개\)/);
  assert.strictEqual(await page.isVisible('text=끄고 가져온 대화 지우기'), false, '가져온 것이 없으면 지우기도 없다');
  await page.click('.setup-step:nth-of-type(3) button');
  await page.waitForFunction(() => document.querySelector('.setup-step:nth-of-type(3) .setup-msg').textContent.includes('가져왔습니다'));
  assert.strictEqual(
    await page.textContent('.setup-step:nth-of-type(3) .setup-msg'),
    '대화 3개에서 말 120개를 가져왔습니다 · 비밀처럼 보이는 글 2곳을 지움.',
  );
  assert.match(await page.textContent('.setup-step:nth-of-type(3) .setup-state'), /가져오기가 켜져 있습니다. 가져온 말 120개/);
  // 지운 것이 없어도 말한다: 비밀을 적은 기억이 있으면 놓쳤다는 뜻이다
  await page.evaluate(() => (window.__clean = true));
  await page.click('.setup-step:nth-of-type(3) button');
  await page.waitForFunction(() => document.querySelector('.setup-step:nth-of-type(3) .setup-msg').textContent.includes('지운 비밀 없음'));
  if (process.argv[2]) await page.screenshot({ path: process.argv[2], fullPage: true });

  // 5-1) 서재를 훑는 중이면 수를 비워 두고, 끝나면 저절로 센다. 세기 전에는 지우지 못한다
  await page.evaluate(() => (window.__indexing = true));
  await page.click('.setup-step:nth-of-type(3) button');
  await page.waitForFunction(() => document.querySelector('.setup-step:nth-of-type(3) .setup-state').textContent.includes('잠시 뒤에 셉니다'));
  const wipe = '.setup-step:nth-of-type(3) >> text=끄고 가져온 대화 지우기';
  assert.strictEqual(await page.isDisabled(wipe), true);
  await page.evaluate(() => (window.__indexing = false));
  await page.waitForFunction(() => document.querySelector('.setup-step:nth-of-type(3) .setup-state').textContent.includes('가져온 말 120개'));
  assert.strictEqual(await page.isDisabled(wipe), false);

  // 5-2) 끄고 지우기: 한 번 누르면 무엇이 지워지는지 말하고, 다른 곳으로 가면 거둔다. 두 번째에 지운다
  const sess = '.setup-step:nth-of-type(3)';
  const said = (t) => page.waitForFunction(([s, t]) => document.querySelector(`${s} .setup-msg`).textContent.includes(t), [sess, t]);
  await page.click(`${sess} >> text=끄고 가져온 대화 지우기`);
  await said('원래 Claude Code 기록은 건드리지 않습니다');
  await page.locator(`${sess} .setup-row button`).first().focus();
  await page.waitForSelector(`${sess} >> text=끄고 가져온 대화 지우기`);
  assert.strictEqual((await calls('forget_sessions')).length, 0);
  // 못 지우면 까닭을 말하고 단추를 남긴다
  await page.evaluate(() => (window.__stuck = true));
  await page.click(`${sess} >> text=끄고 가져온 대화 지우기`);
  if (process.argv[2]) await page.screenshot({ path: process.argv[2].replace('.png', '-forget.png'), fullPage: true });
  await page.click(`${sess} >> text=정말 지우기`);
  await said('다 지우지 못했습니다: 서재 색인을 열지 못했습니다');
  await page.evaluate(() => (window.__stuck = false));
  await page.click(`${sess} >> text=끄고 가져온 대화 지우기`);
  await page.click(`${sess} >> text=정말 지우기`);
  await said('대화 3개(말 120개)를 지웠습니다. 1개는 이 서재에 사본이 없었습니다');
  assert.strictEqual((await calls('forget_sessions')).length, 2);
  assert.strictEqual(await page.isVisible(`${sess} >> text=지우기`), false);
  assert.strictEqual(await page.evaluate(() => document.activeElement.textContent), '가져오기', '초점을 잃지 않는다');
  assert.match(await page.textContent(`${sess} .setup-state`), /대화 3개.*를 찾았습니다/);

  // 6) 첫 글: 쓸 수 없는 제목은 까닭, 맞으면 화면이 닫히고 그 글이 열린다
  await page.fill('input[aria-label="새 글 제목"] >> nth=-1', '<b>제목</b>');
  await page.click('text=만들고 쓰기');
  await page.waitForFunction(() => document.querySelector('.setup-step:nth-of-type(5) .setup-msg').textContent.includes('쓸 수 없는'));
  assert.strictEqual(await page.locator('#setup b').count(), 0, '글은 HTML이 아니다');
  await page.fill('input[aria-label="새 글 제목"] >> nth=-1', '긴 문맥');
  await page.click('text=만들고 쓰기');
  await page.waitForFunction(() => document.querySelector('#setup').hidden);
  assert.strictEqual((await calls('open_doc')).at(-1).args.path, '/home/me/여백/글/긴 문맥/본문.txt');
  assert.strictEqual(await page.textContent('#title'), '/home/me/여백/글/긴 문맥/본문.txt');

  // 7) 키는 save_key로만 건너갔고, 화면 어디에도 없다
  const all = await page.evaluate(() => window.__calls);
  assert.deepStrictEqual(
    all.filter((c) => JSON.stringify(c.args).includes('SECRET')).map((c) => c.cmd),
    ['save_key', 'save_key'],
  );
  assert.ok(!(await page.content()).includes('SECRET'));

  // 8) 글씨(11-1): 시작할 때 설정 값이 편집기에 걸려 있다(명조, 20px, 2.2, 600px). 패널 글씨는 그대로
  const editorStyle = () =>
    page.evaluate(() => {
      const c = getComputedStyle(document.querySelector('.cm-content'));
      const sc = getComputedStyle(document.querySelector('.cm-scroller'));
      return { size: c.fontSize, width: c.maxWidth, line: c.lineHeight, font: sc.fontFamily };
    });
  let st = await editorStyle();
  assert.deepStrictEqual([st.size, st.width], ['20px', '600px']);
  assert.strictEqual(st.line, `${20 * 2.2}px`);
  assert.match(st.font, /Myungjo|Serif/);
  assert.doesNotMatch(await page.evaluate(() => getComputedStyle(document.querySelector('.panel, #panel, aside') ?? document.body).fontFamily), /Myungjo/);
  await menu(page, '#settings');
  await page.waitForSelector('#setup:not([hidden])');
  assert.strictEqual(await page.inputValue('.setup-type select'), 'serif');
  // 끌면 바로 보이고(저장 전), 손을 떼면 저장한다
  const slide = (key, value, change) =>
    page.evaluate(([key, value, change]) => {
      const i = document.querySelector(`.setup-type input[data-key="${key}"]`);
      i.value = String(value);
      i.dispatchEvent(new Event('input', { bubbles: true }));
      if (change) i.dispatchEvent(new Event('change', { bubbles: true }));
    }, [key, value, change]);
  await slide('size', 24, false);
  assert.strictEqual((await editorStyle()).size, '24px');
  assert.strictEqual((await calls('save_editor')).length, 0);
  await slide('size', 24, true);
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === 'save_editor'));
  assert.deepStrictEqual((await calls('save_editor'))[0].args.editor, { font: 'serif', size: 24, line_height: 2.2, width: 600 });
  assert.match(await page.textContent('.setup-type'), /24px/);
  // 직접 적은 글꼴: CSS가 될 수 없는 이름은 거절되고 편집기에 걸리지 않는다
  await page.selectOption('.setup-type select', 'custom');
  await page.fill('.setup-type input[type="text"]', 'x; color: red');
  await page.press('.setup-type input[type="text"]', 'Enter');
  await page.waitForFunction(() => /글꼴 이름은/.test(document.querySelector('#setup').textContent));
  assert.doesNotMatch((await editorStyle()).font, /color/);
  await page.fill('.setup-type input[type="text"]', 'Pretendard');
  await page.press('.setup-type input[type="text"]', 'Enter');
  await page.waitForFunction(() => window.__calls.filter((c) => c.cmd === 'save_editor').at(-1).args.editor.font === 'Pretendard');
  await page.waitForFunction(() => getComputedStyle(document.querySelector('.cm-scroller')).fontFamily.startsWith('Pretendard') || getComputedStyle(document.querySelector('.cm-scroller')).fontFamily.startsWith('"Pretendard"'));
  // 기본값으로
  await page.click('.setup-step >> text=기본값으로');
  await page.waitForFunction(() => getComputedStyle(document.querySelector('.cm-content')).fontSize === '17px');
  assert.deepStrictEqual((await calls('save_editor')).at(-1).args.editor, { font: 'sans', size: 17, line_height: 1.9, width: 720 });
  await page.keyboard.press('Escape');

  // 9) 설정으로 다시 열고 Esc로 닫는다. 새 글은 막대에서도 만든다
  await menu(page, '#settings');
  await page.waitForSelector('#setup:not([hidden])');
  assert.strictEqual(await page.textContent('#setup-title'), '설정');
  await page.keyboard.press('Escape');
  assert.strictEqual(await page.isVisible('#setup'), false);
  await menu(page, '#new');
  await page.fill('#new-title', '둘째 글');
  await page.press('#new-title', 'Enter');
  await page.waitForFunction(() => document.querySelector('#title').textContent.includes('둘째 글'));
  assert.strictEqual(await page.isVisible('#new-form'), false);

  // 10) 키를 지우면 다시 알리고, 단추는 키가 없는 역할만 바꾼다(OpenAI로 고른 대화와 사진은 그대로)
  await menu(page, '#settings');
  await page.waitForSelector('select[data-role=chat] option[value="openai/gpt-x"]', { state: 'attached' });
  await page.selectOption('select[data-role=chat]', 'openai/gpt-x');
  await page.waitForFunction(() => window.__calls.filter((c) => c.cmd === 'save_models').length === 3);
  await page.evaluate(() => (window.__noCli = true));
  // 키 칸은 열 때마다 접혀 있고, 어느 회사의 키가 있는지는 접은 채로 보인다
  assert.strictEqual(await page.isVisible('.setup-key'), false);
  assert.match(await page.textContent('.setup-keys > summary'), / · 키 있음: Anthropic, OpenAI$/);
  await page.click('.setup-keys > summary');
  await page.click(`${A} >> text=키체인에서 지우기`);
  await page.waitForFunction(() => document.querySelector('.setup-need').textContent.includes('찾지 못했습니다'));
  assert.strictEqual(await page.isVisible('.setup-need button'), false, 'Claude Code가 없으면 단추도 없다');
  await page.keyboard.press('Escape');
  // Claude Code가 없으면 길은 키뿐이다. 한 번 펴 주고, 접으면 다시 펴지 않는다
  await menu(page, '#settings');
  await page.waitForSelector(`${A} input[type=password]`);
  await page.click('.setup-keys > summary');
  await page.selectOption('select[data-role=chat]', 'openai/gpt-x');
  await page.waitForTimeout(200);
  assert.strictEqual(await page.isVisible('.setup-key'), false);
  await page.keyboard.press('Escape');
  await page.evaluate(() => (window.__noCli = false));
  await menu(page, '#settings');
  await page.waitForSelector('.setup-need button:not([hidden])');
  assert.match(await page.textContent('.setup-need'), /^자동 수집, 써줘에 고른/);
  await page.click('.setup-need button');
  await page.waitForFunction(() => document.querySelector('.setup-need').hidden);
  assert.deepStrictEqual((await calls('save_models')).at(-1).args.models, {
    chat: 'openai/gpt-x',
    auto: 'claude-code/default',
    make: 'claude-code/default',
    photo: 'openai/gpt-image-x',
  });
  assert.strictEqual(await page.inputValue('select[data-role=make]'), 'claude-code/default');
  assert.strictEqual(await page.evaluate(() => document.activeElement.dataset.role), 'chat', '초점을 잃지 않는다');
  // 사진은 Claude Code로 바꿀 수 없다: 그 줄에만 말하고 단추로 건드리지 않는다
  await page.click('.setup-keys > summary');
  await page.click(`${O} >> text=키체인에서 지우기`);
  await page.waitForFunction(() => /^대화에 고른/.test(document.querySelector('.setup-need').textContent));
  assert.match((await noKey())[3], /^OpenAI API 키가 없어/);
  await page.click('.setup-need button');
  await page.waitForFunction(() => document.querySelector('.setup-need').hidden);
  const last = (await calls('save_models')).at(-1).args.models;
  assert.deepStrictEqual([last.chat, last.photo], ['claude-code/default', 'openai/gpt-image-x']);

  // 설정 파일에 틀린 줄이 있다: 서재를 읽었으면 글은 그대로 열리고 까닭을 알린다. 설정 화면에도 남는다
  const why = '설정 파일(/c/config.toml)에서 읽지 못한 줄은 빼고 열었습니다. 6번째 줄(auto_tokens_per_day)을 읽지 못했습니다: 숫자에는 쉼표를 넣지 않습니다. 100000처럼 적어 주세요';
  await page.addInitScript((why) => { window.__broken = why; window.__kept = '/집/여백'; window.__initial = '/집/여백/글/가/본문.txt'; }, why);
  await page.reload();
  await page.waitForFunction(() => document.querySelector('#notice').textContent.includes('6번째 줄'));
  assert.strictEqual(await page.isVisible('#setup'), false, '첫 실행 화면이 뜨지 않는다');
  assert.strictEqual((await calls('open_doc')).length, 1);
  assert.match(await page.textContent('#notice'), /다시 켜 주세요\.$/);
  await menu(page, '#settings');
  await page.waitForSelector('#setup:not([hidden])');
  assert.strictEqual(await page.textContent('#setup-title'), '설정');
  assert.match(await page.textContent('#setup [role=alert]'), /쉼표를 넣지 않습니다/);
  // 서재까지 읽지 못했으면 처음부터 하라고 하지 않는다
  await page.addInitScript(() => { window.__kept = null; });
  await page.reload();
  await page.waitForSelector('#setup:not([hidden])');
  assert.strictEqual(await page.textContent('#setup-title'), '설정을 읽지 못했습니다');
  assert.strictEqual(await page.isVisible('#setup [role=alert]'), true);
  if (process.argv[2]) await page.screenshot({ path: process.argv[2].replace(/(\.png)?$/, '-broken.png') });

  await browser.close();
  console.log('ALL OK');
})().catch((e) => { console.error(e); process.exit(1); });
