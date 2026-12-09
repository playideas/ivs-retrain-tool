// 글자 수 기준 (설계 8.5): NFC 정규화 후 유니코드 코드포인트 수. s.length(UTF-16 단위)는 쓰지 않는다.

export const MEMO_MAX = 40;

export function charCount(s: string): number {
  return [...s.normalize("NFC")].length;
}

/** 40자를 넘으면 앞 40자만 남긴다. 넘지 않으면 입력을 그대로 돌려준다(IME 조합 유지). */
export function clampMemo(s: string, max = MEMO_MAX): string {
  const chars = [...s.normalize("NFC")];
  return chars.length > max ? chars.slice(0, max).join("") : s;
}

/** 1240 → "1,240" */
export function formatCount(n: number): string {
  return n.toLocaleString("ko-KR");
}

/** 파일명에서 확장자를 뺀 부분 */
export function stemOf(fileName: string): string {
  const i = fileName.lastIndexOf(".");
  return i > 0 ? fileName.slice(0, i) : fileName;
}

/** 지금 시각을 배치 이름 형식(YYYY-MM-DD_HHMMSS, 로컬 시간)으로 */
export function nowBatchTs(d = new Date()): string {
  const p = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}_${p(d.getHours())}${p(d.getMinutes())}${p(d.getSeconds())}`;
}

/** Windows 경로 결합 */
export function joinPath(dir: string, name: string): string {
  return dir.endsWith("\\") || dir.endsWith("/") ? dir + name : `${dir}\\${name}`;
}
