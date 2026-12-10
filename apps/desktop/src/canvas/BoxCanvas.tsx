/*
 * 박스 편집 캔버스 — labelImg(libs/canvas.py)의 그리기·선택·이동·크기 조절 동작을 Canvas 2D로 옮긴 것.
 * labelImg: Copyright (c) 2015-Present Tzutalin, MIT License (THIRD_PARTY_LICENSES/labelImg-LICENSE.txt)
 *
 * 박스는 이미지 픽셀 좌표로 받고, 화면 변환(확대·이동)은 이 컴포넌트 안에서만 한다.
 *
 * 박스 그리기: 좌상단 클릭 → 우하단 클릭(버튼을 누르고 있을 필요 없음). 누른 채 끌어서 그려도 된다.
 *   첫 클릭 뒤 Esc나 우클릭으로 취소한다.
 */
import { forwardRef, useCallback, useEffect, useImperativeHandle, useLayoutEffect, useRef, useState } from "react";
import type { ClassDef } from "../profile/types";
import { keyCode } from "../lib/keys";
import {
  clampPoint,
  handleAfterResize,
  hitBox,
  hitHandle,
  isValidSize,
  moveRect,
  rectFromPoints,
  resizeRect,
  type Box,
  type Handle,
  type Point,
  type Rect,
} from "./geometry";

export type EditMode = "draw" | "select";

export interface BoxCanvasHandle {
  zoomIn: () => void;
  zoomOut: () => void;
  fit: () => void;
}

interface Props {
  imageUrl: string | null;
  imageWidth: number;
  imageHeight: number;
  boxes: Box[];
  selectedId: string | null;
  mode: EditMode;
  classes: ClassDef[];
  /** 그렸지만 아직 클래스를 고르지 않은 박스 */
  pending: Rect | null;
  onSelect: (id: string | null) => void;
  onDrawn: (rect: Rect, client: Point) => void;
  onBoxChange: (id: string, rect: Rect) => void;
  onEditClass: (id: string, client: Point) => void;
  onContextMenu: (id: string, client: Point) => void;
}

type Drag =
  | { kind: "draw"; start: Point; cur: Point; sx: number; sy: number }
  | { kind: "move"; id: string; start: Point; orig: Rect; rect: Rect }
  | { kind: "resize"; id: string; handle: Handle; rect: Rect; orig: Rect }
  | { kind: "pan"; sx: number; sy: number; ox: number; oy: number };

interface View {
  s: number;
  ox: number;
  oy: number;
  /** true면 창 크기가 바뀔 때 다시 맞춘다(사용자가 확대·이동하기 전까지) */
  auto: boolean;
}

const HANDLE_PX = 8;
const HIT_PX = 7;
/** 누른 채 이만큼(화면 px) 움직였으면 끌어서 그린 것으로, 아니면 첫 꼭짓점 클릭으로 본다 */
const CLICK_PX = 4;
const MIN_SCALE = 0.02;
const MAX_SCALE = 40;

export const BoxCanvas = forwardRef<BoxCanvasHandle, Props>(function BoxCanvas(props, ref) {
  const wrapRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const imgRef = useRef<HTMLImageElement | null>(null);
  const viewRef = useRef<View>({ s: 1, ox: 0, oy: 0, auto: true });
  const dragRef = useRef<Drag | null>(null);
  /** 클릭 두 번 그리기: 찍어 둔 첫 꼭짓점 (이미지 좌표) */
  const anchorRef = useRef<Point | null>(null);
  const hoverRef = useRef<Point | null>(null);
  const spaceRef = useRef(false);
  const propsRef = useRef(props);
  propsRef.current = props;
  const rafRef = useRef(0);
  const [cursor, setCursor] = useState("default");
  const [loading, setLoading] = useState(false);

  const draw = useCallback(() => {
    rafRef.current = 0;
    const canvas = canvasRef.current;
    const ctx = canvas?.getContext("2d");
    if (!canvas || !ctx) return;
    const p = propsRef.current;
    const dpr = window.devicePixelRatio || 1;
    const cw = canvas.width / dpr;
    const ch = canvas.height / dpr;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.fillStyle = "#2a2e35";
    ctx.fillRect(0, 0, cw, ch);
    const img = imgRef.current;
    if (!img) return;
    const { s, ox, oy } = viewRef.current;
    ctx.imageSmoothingEnabled = s < 2;
    ctx.drawImage(img, ox, oy, p.imageWidth * s, p.imageHeight * s);

    const drag = dragRef.current;
    const toScreen = (r: Rect) => ({ x: r.x1 * s + ox, y: r.y1 * s + oy, w: (r.x2 - r.x1) * s, h: (r.y2 - r.y1) * s });

    const drawRect = (r: Rect, color: string, dashed: boolean, selected: boolean, label?: string) => {
      const q = toScreen(r);
      ctx.save();
      if (selected) {
        ctx.fillStyle = color + "2e";
        ctx.fillRect(q.x, q.y, q.w, q.h);
      }
      ctx.lineWidth = selected ? 2.5 : 2;
      ctx.strokeStyle = color;
      ctx.setLineDash(dashed ? [6, 4] : []);
      ctx.strokeRect(Math.round(q.x) + 0.5, Math.round(q.y) + 0.5, Math.round(q.w), Math.round(q.h));
      ctx.setLineDash([]);
      if (label) {
        ctx.font = "12px 'Malgun Gothic', sans-serif";
        const tw = ctx.measureText(label).width + 8;
        const ty = q.y >= 18 ? q.y - 18 : q.y;
        ctx.fillStyle = color;
        ctx.fillRect(q.x, ty, tw, 18);
        ctx.fillStyle = "#fff";
        ctx.fillText(label, q.x + 4, ty + 13);
      }
      if (selected) {
        for (const [hx, hy] of [
          [q.x, q.y],
          [q.x + q.w, q.y],
          [q.x + q.w, q.y + q.h],
          [q.x, q.y + q.h],
        ]) {
          ctx.fillStyle = "#fff";
          ctx.fillRect(hx - HANDLE_PX / 2, hy - HANDLE_PX / 2, HANDLE_PX, HANDLE_PX);
          ctx.strokeStyle = color;
          ctx.lineWidth = 1.5;
          ctx.strokeRect(hx - HANDLE_PX / 2, hy - HANDLE_PX / 2, HANDLE_PX, HANDLE_PX);
        }
      }
      ctx.restore();
    };

    for (const b of p.boxes) {
      const r = drag && (drag.kind === "move" || drag.kind === "resize") && drag.id === b.id ? drag.rect : b;
      const cls = p.classes[b.classId];
      drawRect(r, cls?.color ?? "#ffffff", !b.saved, b.id === p.selectedId, cls?.label ?? `#${b.classId}`);
    }
    if (p.pending) drawRect(p.pending, "#ffffff", true, false);
    if (drag?.kind === "draw") drawRect(rectFromPoints(drag.start, drag.cur), "#ffd60a", true, false);
    const hv = hoverRef.current;
    const anchor = anchorRef.current;
    if (anchor && p.mode === "draw" && !p.pending) {
      if (hv) drawRect(rectFromPoints(anchor, clampPoint(hv, p.imageWidth, p.imageHeight)), "#ffd60a", true, false);
      ctx.save();
      ctx.fillStyle = "#ffd60a";
      ctx.fillRect(anchor.x * s + ox - 3, anchor.y * s + oy - 3, 6, 6);
      ctx.restore();
    }

    // 그리기 모드 십자선 (labelImg와 같이)
    if (p.mode === "draw" && hv && !drag && !p.pending) {
      const x = hv.x * s + ox;
      const y = hv.y * s + oy;
      ctx.save();
      ctx.strokeStyle = "rgba(255,255,255,0.55)";
      ctx.lineWidth = 1;
      ctx.beginPath();
      ctx.moveTo(ox, Math.round(y) + 0.5);
      ctx.lineTo(ox + p.imageWidth * s, Math.round(y) + 0.5);
      ctx.moveTo(Math.round(x) + 0.5, oy);
      ctx.lineTo(Math.round(x) + 0.5, oy + p.imageHeight * s);
      ctx.stroke();
      ctx.restore();
    }
  }, []);

  const requestDraw = useCallback(() => {
    if (!rafRef.current) rafRef.current = requestAnimationFrame(draw);
  }, [draw]);

  const fit = useCallback(() => {
    const wrap = wrapRef.current;
    const p = propsRef.current;
    if (!wrap || !p.imageWidth || !p.imageHeight) return;
    const cw = wrap.clientWidth;
    const ch = wrap.clientHeight;
    const s = Math.min(cw / p.imageWidth, ch / p.imageHeight) * 0.96;
    viewRef.current = { s, ox: (cw - p.imageWidth * s) / 2, oy: (ch - p.imageHeight * s) / 2, auto: true };
    requestDraw();
  }, [requestDraw]);

  const zoomAt = useCallback(
    (factor: number, sx: number, sy: number) => {
      const v = viewRef.current;
      const s = Math.min(Math.max(v.s * factor, MIN_SCALE), MAX_SCALE);
      viewRef.current = { s, ox: sx - (sx - v.ox) * (s / v.s), oy: sy - (sy - v.oy) * (s / v.s), auto: false };
      requestDraw();
    },
    [requestDraw],
  );

  useImperativeHandle(ref, () => ({
    zoomIn: () => {
      const w = wrapRef.current;
      if (w) zoomAt(1.25, w.clientWidth / 2, w.clientHeight / 2);
    },
    zoomOut: () => {
      const w = wrapRef.current;
      if (w) zoomAt(0.8, w.clientWidth / 2, w.clientHeight / 2);
    },
    fit,
  }));

  // 이미지 로드
  useEffect(() => {
    imgRef.current = null;
    dragRef.current = null;
    anchorRef.current = null;
    requestDraw();
    if (!props.imageUrl) return;
    let alive = true;
    setLoading(true);
    const im = new Image();
    im.decoding = "async";
    im.onload = () => {
      if (!alive) return;
      imgRef.current = im;
      setLoading(false);
      fit();
    };
    im.onerror = () => alive && setLoading(false);
    im.src = props.imageUrl;
    return () => {
      alive = false;
    };
  }, [props.imageUrl, fit, requestDraw]);

  // 속성이 바뀌면 다시 그린다
  useEffect(requestDraw, [props.boxes, props.selectedId, props.mode, props.pending, requestDraw]);

  // 캔버스 크기 = 영역 크기 (고해상도 화면 대응)
  useLayoutEffect(() => {
    const wrap = wrapRef.current;
    const canvas = canvasRef.current;
    if (!wrap || !canvas) return;
    const ro = new ResizeObserver(() => {
      const dpr = window.devicePixelRatio || 1;
      canvas.width = Math.max(1, Math.floor(wrap.clientWidth * dpr));
      canvas.height = Math.max(1, Math.floor(wrap.clientHeight * dpr));
      canvas.style.width = `${wrap.clientWidth}px`;
      canvas.style.height = `${wrap.clientHeight}px`;
      if (viewRef.current.auto) fit();
      else requestDraw();
    });
    ro.observe(wrap);
    return () => ro.disconnect();
  }, [fit, requestDraw]);

  // 휠: Ctrl+휠 확대·축소(커서 기준), 휠 상하 이동, Shift+휠 좌우 이동
  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      const r = canvas.getBoundingClientRect();
      if (e.ctrlKey) {
        zoomAt(Math.exp(-e.deltaY * 0.0015), e.clientX - r.left, e.clientY - r.top);
      } else {
        const v = viewRef.current;
        viewRef.current = e.shiftKey ? { ...v, ox: v.ox - e.deltaY, auto: false } : { ...v, ox: v.ox - e.deltaX, oy: v.oy - e.deltaY, auto: false };
        requestDraw();
      }
    };
    canvas.addEventListener("wheel", onWheel, { passive: false });
    return () => canvas.removeEventListener("wheel", onWheel);
  }, [zoomAt, requestDraw]);

  // Space 누른 채 드래그 = 이동, Esc = 그리던 박스 취소
  useEffect(() => {
    const isInput = (t: EventTarget | null) => t instanceof HTMLElement && (t.tagName === "INPUT" || t.tagName === "TEXTAREA");
    const down = (e: KeyboardEvent) => {
      if (keyCode(e) === "Space" && !isInput(e.target)) {
        e.preventDefault();
        if (!spaceRef.current) {
          spaceRef.current = true;
          setCursor("grab");
        }
      } else if (keyCode(e) === "Escape" && (dragRef.current?.kind === "draw" || anchorRef.current)) {
        if (dragRef.current?.kind === "draw") dragRef.current = null;
        anchorRef.current = null;
        requestDraw();
      }
    };
    const up = (e: KeyboardEvent) => {
      if (keyCode(e) === "Space") {
        spaceRef.current = false;
        setCursor(propsRef.current.mode === "draw" ? "crosshair" : "default");
      }
    };
    window.addEventListener("keydown", down);
    window.addEventListener("keyup", up);
    return () => {
      window.removeEventListener("keydown", down);
      window.removeEventListener("keyup", up);
    };
  }, [requestDraw]);

  useEffect(() => {
    setCursor(props.mode === "draw" ? "crosshair" : "default");
    anchorRef.current = null;
  }, [props.mode]);

  const toImage = (e: { clientX: number; clientY: number }): Point => {
    const r = canvasRef.current!.getBoundingClientRect();
    const { s, ox, oy } = viewRef.current;
    return { x: (e.clientX - r.left - ox) / s, y: (e.clientY - r.top - oy) / s };
  };

  const onPointerDown = (e: React.PointerEvent<HTMLCanvasElement>) => {
    const p = propsRef.current;
    if (!imgRef.current) return;
    const pt = toImage(e);
    const { w, h } = { w: p.imageWidth, h: p.imageHeight };

    if (e.button === 1 || (e.button === 0 && spaceRef.current)) {
      e.preventDefault();
      const v = viewRef.current;
      dragRef.current = { kind: "pan", sx: e.clientX, sy: e.clientY, ox: v.ox, oy: v.oy };
      setCursor("grabbing");
      e.currentTarget.setPointerCapture(e.pointerId);
      return;
    }
    if (e.button === 2) {
      if (anchorRef.current) {
        // 첫 꼭짓점만 찍은 상태면 우클릭 = 취소
        anchorRef.current = null;
        requestDraw();
        return;
      }
      const hit = hitBox(p.boxes, pt, p.selectedId);
      if (hit) {
        p.onSelect(hit.id);
        p.onContextMenu(hit.id, { x: e.clientX, y: e.clientY });
      }
      return;
    }
    if (e.button !== 0 || p.pending) return;

    if (p.mode === "draw") {
      const anchor = anchorRef.current;
      if (anchor) {
        // 두 번째 클릭: 박스 완성. 첫 꼭짓점과 거의 같은 곳이면 무시하고 계속 기다린다.
        const r = rectFromPoints(anchor, clampPoint(pt, w, h));
        if (isValidSize(r)) {
          anchorRef.current = null;
          p.onDrawn(r, { x: e.clientX, y: e.clientY });
        }
        requestDraw();
        return;
      }
      const start = clampPoint(pt, w, h);
      dragRef.current = { kind: "draw", start, cur: start, sx: e.clientX, sy: e.clientY };
    } else {
      const tol = HIT_PX / viewRef.current.s;
      const sel = p.boxes.find((b) => b.id === p.selectedId);
      const handle = sel ? hitHandle(sel, pt, tol) : null;
      if (sel && handle !== null) {
        dragRef.current = { kind: "resize", id: sel.id, handle, rect: { ...sel }, orig: { ...sel } };
      } else {
        const hit = hitBox(p.boxes, pt, p.selectedId);
        p.onSelect(hit?.id ?? null);
        if (hit) dragRef.current = { kind: "move", id: hit.id, start: pt, orig: { ...hit }, rect: { ...hit } };
      }
    }
    e.currentTarget.setPointerCapture(e.pointerId);
    requestDraw();
  };

  const onPointerMove = (e: React.PointerEvent<HTMLCanvasElement>) => {
    const p = propsRef.current;
    const pt = toImage(e);
    hoverRef.current = pt;
    const d = dragRef.current;
    const { w, h } = { w: p.imageWidth, h: p.imageHeight };
    if (d?.kind === "pan") {
      viewRef.current = { ...viewRef.current, ox: d.ox + (e.clientX - d.sx), oy: d.oy + (e.clientY - d.sy), auto: false };
    } else if (d?.kind === "draw") {
      d.cur = clampPoint(pt, w, h);
    } else if (d?.kind === "move") {
      d.rect = moveRect(d.orig, pt.x - d.start.x, pt.y - d.start.y, w, h);
    } else if (d?.kind === "resize") {
      d.rect = resizeRect(d.rect, d.handle, pt, w, h);
      d.handle = handleAfterResize(d.rect, clampPoint(pt, w, h));
    } else if (!spaceRef.current && p.mode === "select") {
      // 커서 모양
      const sel = p.boxes.find((b) => b.id === p.selectedId);
      const handle = sel ? hitHandle(sel, pt, HIT_PX / viewRef.current.s) : null;
      if (handle !== null) setCursor(handle === 0 || handle === 2 ? "nwse-resize" : "nesw-resize");
      else setCursor(hitBox(p.boxes, pt, p.selectedId) ? "move" : "default");
    }
    requestDraw();
  };

  const onPointerUp = (e: React.PointerEvent<HTMLCanvasElement>) => {
    const p = propsRef.current;
    const d = dragRef.current;
    dragRef.current = null;
    if (e.currentTarget.hasPointerCapture(e.pointerId)) e.currentTarget.releasePointerCapture(e.pointerId);
    if (!d) return;
    if (d.kind === "pan") {
      setCursor(spaceRef.current ? "grab" : p.mode === "draw" ? "crosshair" : "default");
    } else if (d.kind === "draw") {
      const r = rectFromPoints(d.start, d.cur);
      const dragged = Math.hypot(e.clientX - d.sx, e.clientY - d.sy) >= CLICK_PX;
      if (dragged && isValidSize(r)) p.onDrawn(r, { x: e.clientX, y: e.clientY });
      else if (!dragged) anchorRef.current = d.start; // 클릭만 했으면 첫 꼭짓점으로 두고 두 번째 클릭을 기다린다
    } else {
      const changed = d.rect.x1 !== d.orig.x1 || d.rect.y1 !== d.orig.y1 || d.rect.x2 !== d.orig.x2 || d.rect.y2 !== d.orig.y2;
      if (changed && isValidSize(d.rect)) p.onBoxChange(d.id, d.rect);
    }
    requestDraw();
  };

  const onDoubleClick = (e: React.MouseEvent<HTMLCanvasElement>) => {
    const p = propsRef.current;
    if (p.mode !== "select") return;
    const hit = hitBox(p.boxes, toImage(e), p.selectedId);
    if (hit) p.onEditClass(hit.id, { x: e.clientX, y: e.clientY });
  };

  return (
    <div ref={wrapRef} className="box-canvas">
      <canvas
        ref={canvasRef}
        style={{ cursor }}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onPointerLeave={() => {
          hoverRef.current = null;
          requestDraw();
        }}
        onDoubleClick={onDoubleClick}
        onContextMenu={(e) => e.preventDefault()}
        onAuxClick={(e) => e.preventDefault()}
      />
      {loading && <div className="canvas-loading">불러오는 중…</div>}
    </div>
  );
});
