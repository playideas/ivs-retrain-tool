import { describe, expect, it } from "vitest";
import { clampRect, handleAfterResize, hitBox, hitHandle, isValidSize, moveRect, rectFromPoints, resizeRect, type Box } from "./geometry";

const box = (id: string, x1: number, y1: number, x2: number, y2: number): Box => ({ id, classId: 0, saved: true, x1, y1, x2, y2 });

describe("geometry (labelImg port)", () => {
  it("normalizes points in any drag direction", () => {
    expect(rectFromPoints({ x: 50, y: 40 }, { x: 10, y: 20 })).toEqual({ x1: 10, y1: 20, x2: 50, y2: 40 });
  });

  it("clamps to image bounds", () => {
    expect(clampRect({ x1: -5, y1: -5, x2: 120, y2: 50 }, 100, 80)).toEqual({ x1: 0, y1: 0, x2: 100, y2: 50 });
  });

  it("rejects boxes under 2px", () => {
    expect(isValidSize({ x1: 0, y1: 0, x2: 1.9, y2: 10 })).toBe(false);
    expect(isValidSize({ x1: 0, y1: 0, x2: 2, y2: 2 })).toBe(true);
  });

  it("move stays inside image", () => {
    expect(moveRect({ x1: 10, y1: 10, x2: 30, y2: 30 }, -50, 100, 100, 100)).toEqual({ x1: 0, y1: 80, x2: 20, y2: 100 });
  });

  it("resize keeps opposite corner and allows flipping", () => {
    const r = { x1: 10, y1: 10, x2: 30, y2: 30 };
    expect(resizeRect(r, 2, { x: 50, y: 60 }, 100, 100)).toEqual({ x1: 10, y1: 10, x2: 50, y2: 60 });
    expect(resizeRect(r, 2, { x: 0, y: 0 }, 100, 100)).toEqual({ x1: 0, y1: 0, x2: 10, y2: 10 });
    expect(handleAfterResize({ x1: 0, y1: 0, x2: 10, y2: 10 }, { x: 0, y: 0 })).toBe(0);
  });

  it("hit tests topmost box, keeps selected one", () => {
    const boxes = [box("a", 0, 0, 50, 50), box("b", 20, 20, 70, 70)];
    expect(hitBox(boxes, { x: 30, y: 30 }, null)?.id).toBe("b");
    expect(hitBox(boxes, { x: 30, y: 30 }, "a")?.id).toBe("a");
    expect(hitBox(boxes, { x: 90, y: 90 }, null)).toBeNull();
  });

  it("finds nearest handle within tolerance", () => {
    expect(hitHandle({ x1: 10, y1: 10, x2: 30, y2: 30 }, { x: 31, y: 29 }, 3)).toBe(2);
    expect(hitHandle({ x1: 10, y1: 10, x2: 30, y2: 30 }, { x: 20, y: 20 }, 3)).toBeNull();
  });
});
