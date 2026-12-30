import { expect, test } from "vitest";

import { live } from "./beside";

test("쓰는 중인 글에는 재료 번호가 보이지 않고 빈칸은 남는다", () => {
  expect(live("그늘은 2.3도 낮다[4]. 그래서 [1, 3] 다르다")).toBe("그늘은 2.3도 낮다. 그래서 다르다");
  expect(live("그늘은 2.3도 낮다[")).toBe("그늘은 2.3도 낮다");
  expect(live("그늘은 2.3도 낮다 [1")).toBe("그늘은 2.3도 낮다");
  expect(live("그날 [평상에 앉은 사람]은")).toBe("그날 [평상에 앉은 사람]은");
});
