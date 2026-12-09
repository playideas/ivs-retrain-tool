/*
 * 박스 편집 기하 로직 — labelImg(libs/canvas.py, libs/shape.py)의 동작을 TypeScript로 옮긴 것.
 *
 * labelImg: Copyright (c) 2015-Present Tzutalin
 * Copyright (C) 2013 MIT, Computer Science and Artificial Intelligence Laboratory.
 * Bryan Russell, Antonio Torralba, William T. Freeman
 * MIT License — 전문은 THIRD_PARTY_LICENSES/labelImg-LICENSE.txt
 *
 * 좌표는 모두 이미지 픽셀(float)이다. 화면 변환은 렌더링 계층(BoxCanvas)에서만 한다(설계 7.5).
 */

export interface Point {
  x: number;
  y: number;
}

export interface Rect {
  x1: number;
  y1: number;
  x2: number;
  y2: number;
}

export interface Box extends Rect {
  id: string;
  classId: number;
  /** false면 저장 전에 새로 그렸거나 추론으로 추가된 박스(점선) */
  saved: boolean;
}

/** 너비나 높이가 2px 미만이면 만들지 않는다(설계 7.5) */
export const MIN_SIZE = 2;

/** 0=좌상, 1=우상, 2=우하, 3=좌하 (labelImg 꼭짓점 순서) */
export type Handle = 0 | 1 | 2 | 3;

export function clampPoint(p: Point, w: number, h: number): Point {
  return { x: Math.min(Math.max(p.x, 0), w), y: Math.min(Math.max(p.y, 0), h) };
}

/** 두 점으로 정규화된 사각형 (x1<x2, y1<y2) */
export function rectFromPoints(a: Point, b: Point): Rect {
  return { x1: Math.min(a.x, b.x), y1: Math.min(a.y, b.y), x2: Math.max(a.x, b.x), y2: Math.max(a.y, b.y) };
}

/** 이미지 경계로 자른다 */
export function clampRect(r: Rect, w: number, h: number): Rect {
  const a = clampPoint({ x: r.x1, y: r.y1 }, w, h);
  const b = clampPoint({ x: r.x2, y: r.y2 }, w, h);
  return rectFromPoints(a, b);
}

export function isValidSize(r: Rect): boolean {
  return r.x2 - r.x1 >= MIN_SIZE && r.y2 - r.y1 >= MIN_SIZE;
}

export function containsPoint(r: Rect, p: Point): boolean {
  return p.x >= r.x1 && p.x <= r.x2 && p.y >= r.y1 && p.y <= r.y2;
}

export function corners(r: Rect): [Point, Point, Point, Point] {
  return [
    { x: r.x1, y: r.y1 },
    { x: r.x2, y: r.y1 },
    { x: r.x2, y: r.y2 },
    { x: r.x1, y: r.y2 },
  ];
}

/** labelImg nearestVertex: tol(이미지 픽셀) 안의 가장 가까운 꼭짓점 */
export function hitHandle(r: Rect, p: Point, tol: number): Handle | null {
  let best: Handle | null = null;
  let bestD = tol;
  corners(r).forEach((c, i) => {
    const d = Math.hypot(c.x - p.x, c.y - p.y);
    if (d <= bestD) {
      bestD = d;
      best = i as Handle;
    }
  });
  return best;
}

/**
 * labelImg selectShapePoint: 위에 그려진(나중에 추가된) 박스부터 찾는다.
 * 선택된 박스가 점을 포함하면 그 박스를 우선한다(겹친 박스에서 선택 유지).
 */
export function hitBox<T extends Box>(boxes: T[], p: Point, selectedId: string | null): T | null {
  const sel = selectedId ? boxes.find((b) => b.id === selectedId) : undefined;
  if (sel && containsPoint(sel, p)) return sel;
  for (let i = boxes.length - 1; i >= 0; i--) {
    if (containsPoint(boxes[i], p)) return boxes[i];
  }
  return null;
}

/** labelImg boundedMoveShape: 박스가 이미지 밖으로 나가지 않도록 이동량을 제한한다 */
export function moveRect(r: Rect, dx: number, dy: number, w: number, h: number): Rect {
  const ddx = Math.min(Math.max(dx, -r.x1), w - r.x2);
  const ddy = Math.min(Math.max(dy, -r.y1), h - r.y2);
  return { x1: r.x1 + ddx, y1: r.y1 + ddy, x2: r.x2 + ddx, y2: r.y2 + ddy };
}

/** labelImg boundedMoveVertex: 꼭짓점을 p로 옮기고 맞은편 꼭짓점은 고정한다 */
export function resizeRect(r: Rect, handle: Handle, p: Point, w: number, h: number): Rect {
  const q = clampPoint(p, w, h);
  const opposite = corners(r)[(handle + 2) % 4];
  return rectFromPoints(opposite, q);
}

/** 크기를 바꾼 뒤 꼭짓점 번호가 뒤집혔을 때 계속 같은 꼭짓점을 잡도록 새 번호를 구한다 */
export function handleAfterResize(r: Rect, p: Point): Handle {
  const left = Math.abs(p.x - r.x1) <= Math.abs(p.x - r.x2);
  const top = Math.abs(p.y - r.y1) <= Math.abs(p.y - r.y2);
  if (top) return left ? 0 : 1;
  return left ? 3 : 2;
}
