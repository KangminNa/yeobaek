/** 복사. 클립보드 권한 없이, 누른 때의 copy 이벤트에 담는다. `rich`는 서식 있는 글(HTML) */
export function copy(plain: string, rich = ""): boolean {
  let done = false;
  const put = (e: ClipboardEvent) => {
    e.preventDefault();
    e.stopImmediatePropagation();
    e.clipboardData?.setData("text/plain", plain);
    if (rich) e.clipboardData?.setData("text/html", rich);
    done = !!e.clipboardData;
  };
  // WebKit은 고른 글이 없으면 이 이벤트를 막아야 복사를 받아 준다
  const allow = (e: Event) => e.preventDefault();
  document.addEventListener("beforecopy", allow, true);
  document.addEventListener("copy", put, true);
  try {
    return document.execCommand("copy") && done;
  } finally {
    document.removeEventListener("copy", put, true);
    document.removeEventListener("beforecopy", allow, true);
  }
}
