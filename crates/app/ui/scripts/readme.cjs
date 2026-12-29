// README의 그림 둘을 다시 찍는다: 머리 그림(cover.png)과 화면(screen.png). 화면이 크게 바뀌면 돌린다.
// `npm run dev`를 띄운 뒤 `npm run readme`. 화면은 진짜이고 글과 답은 여기 적은 보기다.
// 보기의 자료 둘은 실제 논문이고, 구절은 초록에 있는 그대로다(지어낸 출처를 넣지 않는다).
const { mkdirSync } = require('fs');
const { join } = require('path');
const { pathToFileURL } = require('url');
const { start } = require('../e2e/lib/app.cjs');

const root = join(__dirname, '../../../..');
const out = join(root, 'docs/images');
const font = pathToFileURL(join(root, 'crates/app/ui/src/fonts/PretendardVariable.woff2')).href;

const HERE = '그해 여름 골목은 유난히 더웠다. 나무가 없어서 그랬을 것이다.';
const TEXT = `느티나무가 베인 것은 유월이었다. 주차할 자리가 모자란다는 까닭이었다. 아침에 나가 보니 밑동만 남아 있었고, 톱밥이 길 끝까지 날려 있었다.

그 아래에는 평상이 있었다. 누가 갖다 놓았는지 아무도 몰랐지만 여름이면 늘 누군가 앉아 있었다.

구청에 전화를 걸었더니 담당자는 나무를 '시설'이라고 불렀다. 시설 하나가 낡아서 치웠다는 말투였다.

${HERE}`;
const NEXT = `짐작만은 아니었다. 축소 모형 실험에서는 나무 한 그루가 건물 벽을 최대 2.3도 식혔다[1]. [그 나무 아래에서 본 것]이 먼저 떠올랐다.

[1] Assessing the Cooling Benefits of Tree Shade, https://doi.org/10.3390/urbansci2010004`;

const card = (id, kind, about, summary, title, doi, quote) => ({
  id, kind, about, summary, sources: [{ title, locator: `https://doi.org/${doi}`, quote }],
  keywords: [], anchor_text: HERE, status: 'new', trigger_reason: '{}', created_at_ms: 1,
});
const CARDS = [
  card('c1', 'evidence', '그늘이 식히는 정도', '축소 모형에서 나무 한 그루가 건물 동쪽 벽을 시간별로 최대 2.3도 식혔다.',
    'Assessing the Cooling Benefits of Tree Shade by an Outdoor Urban Physical Scale Model at Tempe, AZ', '10.3390/urbansci2010004',
    'a single tree located at the southeast of the building can provide up to 2.3 °C hourly cooling benefits to east facade of the building'),
  card('c2', 'counter', '그늘이 넓다고 더 시원할까', '상하이 가로수를 재 보니, 그늘이 넓을수록 더 시원하다는 한결같은 관계는 없었다.',
    'Strong Tree-Size but Weak Shade–Temperature Associations', '10.3390/plants15213380',
    'providing no evidence of a consistent positive relationship'),
];

function fake({ TEXT, HERE, NEXT, CARDS }) {
  const { opened, suggested } = window.__fake;
  const at = (t) => [TEXT.indexOf(t), TEXT.indexOf(t) + t.length];
  const version = (what, why, text, make) => ({
    what, why, text, make, after: at(HERE), tail: HERE,
    basis: [
      { kind: 'here', title: '', text: HERE, card: null, range: at(HERE) },
      { kind: 'card', title: '그늘이 식히는 정도', text: CARDS[0].sources[0].quote, card: 'c1', range: null },
    ],
  });
  const item = (index, v) => ({ event: 7, index, placed: false, off: false, versions: [v] });
  const now = {
    focus: ['그늘', '골목', '느티나무'],
    hesitations: [{ at_ms: 1, deleted: '확실히 나무 때문이다', sentence: '나무가 없어서 그랬을 것이다.' }],
    purpose: { has_topic: true, covered: ['나무', '골목'], missing: ['이웃'], avoided: [] },
    today: { typed: 214, doc_chars: TEXT.length },
    next: { weight: 2.5, threshold: 5, waiting_on: ['weight'], hold: null },
  };
  const names = ['글 종류', '누가 읽나', '한 문장으로'];
  window.__fake.install(async (cmd, args) => {
    if (cmd === 'suggest_view')
      return suggested({
        done: { event: 7, at: Date.now(), model: '보기' },
        items: [
          item(0, version('짐작을 확인한 숫자', '더위의 까닭을 짐작으로만 적었습니다', NEXT, 100)),
          item(1, version('전화를 끊은 뒤', '구청의 말 다음이 비어 있습니다', '전화를 끊고 한참 서 있었다.', 101)),
        ],
      });
    if (cmd === 'open_doc')
      return opened(args, {
        title: '베인 나무', text: TEXT, cards: CARDS, now,
        purpose: { kind: 'essay', version: 1, layouts: { paper: names, essay: names }, fields: [['글 종류', '에세이'], ['누가 읽나', '같은 동네에 사는 사람'], ['한 문장으로', '나무는 시설이 아니라 이웃이다']] },
      });
    if (cmd === 'spent_view') return { total: 128_000, cached: 0, before: 0, rows: [] };
    return null;
  });
}

// 머리 그림: 앱의 화면과 같은 짜임. 왼쪽은 크게 쓰는 사람의 글, 오른쪽 여백은 작게 앱의 말
const cover = `<!doctype html><meta charset="utf-8"><style>
@font-face { font-family: P; src: url(${font}); font-weight: 45 920; }
body { margin: 0; }
main { box-sizing: border-box; width: 1200px; height: 420px; padding: 0 72px; background: #fff; color: #000; font-family: P; display: grid; grid-template-columns: 1fr 250px; align-content: center; column-gap: 60px; word-break: keep-all; }
b { font-size: 84px; line-height: 1.2; letter-spacing: -.02em; white-space: nowrap; }
b i { display: inline-block; width: 5px; height: 84px; margin-left: 14px; background: #000; vertical-align: -14px; }
p { margin: 24px 0 0; font-size: 22px; line-height: 1.6; }
strong { display: block; }
</style><main><b>글은 내가 쓴다.<i></i></b><p><strong>여백</strong>자료와 다음 글은<br>옆에서 찾아 둔다.</p></main>`;

(async () => {
  mkdirSync(out, { recursive: true });
  const { browser, page } = await start({ width: 1440, height: 900, scale: 2 });
  // 글쇠 이름을 맥의 것으로 보인다
  await page.addInitScript(() => Object.defineProperty(navigator, 'platform', { get: () => 'MacIntel' }));
  await page.addInitScript(fake, { TEXT, HERE, NEXT, CARDS });
  await page.goto('/');
  await page.evaluate(() => window.yeobaek.openPath('/서재/글/베인 나무/본문.txt'));
  await page.waitForSelector('#suggest .suggestion');
  await page.waitForSelector('#cards .card');
  await page.evaluate(() => document.fonts.ready);
  // 흰 바탕의 README에서도 화면의 끝이 보이게 테두리를 두른다
  await page.addStyleTag({ content: 'body::after { content: ""; position: fixed; inset: 0; border: 1px solid #b8b8b8; pointer-events: none; z-index: 99; }' });
  await page.screenshot({ path: join(out, 'screen.png') });

  // 파일의 글꼴은 파일 쪽에서만 읽힌다
  const html = join(require('os').tmpdir(), `yeobaek-cover-${process.pid}.html`);
  require('fs').writeFileSync(html, cover);
  const top = await browser.newPage({ viewport: { width: 1200, height: 420 }, deviceScaleFactor: 2 });
  await top.goto(pathToFileURL(html).href);
  await top.evaluate(() => document.fonts.ready);
  await top.screenshot({ path: join(out, 'cover.png') });
  require('fs').rmSync(html);
  await browser.close();
})().catch((e) => { console.error(e); process.exit(1); });
