// 단축키 판별: 한글 입력 상태에서도 동작하도록 물리 키(e.code)로 본다.
// 원격 제어·가상 키보드처럼 스캔 코드 없이 들어오는 입력은 e.code가 비어 있으므로 keyCode로 보완한다.
const NAMED: Record<number, string> = {
  8: "Backspace",
  13: "Enter",
  27: "Escape",
  32: "Space",
  37: "ArrowLeft",
  38: "ArrowUp",
  39: "ArrowRight",
  40: "ArrowDown",
  46: "Delete",
};

export function keyCode(e: { code: string; keyCode: number }): string {
  if (e.code) return e.code;
  const k = e.keyCode;
  if (k >= 65 && k <= 90) return `Key${String.fromCharCode(k)}`;
  if (k >= 48 && k <= 57) return `Digit${k - 48}`;
  if (k >= 96 && k <= 105) return `Numpad${k - 96}`;
  return NAMED[k] ?? "";
}
