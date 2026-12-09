import { describe, expect, it } from "vitest";
import { charCount, clampMemo, formatCount, nowBatchTs, stemOf } from "./text";

describe("memo length (8.5)", () => {
  it("counts Korean syllables as 1", () => {
    expect(charCount("가".repeat(40))).toBe(40);
  });
  it("normalizes NFD before counting", () => {
    expect(charCount("가".repeat(40))).toBe(40);
  });
  it("counts emoji as one code point, not UTF-16 units", () => {
    expect(charCount("😀")).toBe(1);
  });
  it("clamps 41 to 40", () => {
    expect(charCount(clampMemo("가".repeat(41)))).toBe(40);
    expect(clampMemo("abc")).toBe("abc");
  });
});

describe("helpers", () => {
  it("formats thousands", () => {
    expect(formatCount(1240)).toBe("1,240");
  });
  it("stem", () => {
    expect(stemOf("a.b.jpg")).toBe("a.b");
    expect(stemOf("noext")).toBe("noext");
  });
  it("batch ts", () => {
    expect(nowBatchTs(new Date(2026, 10, 26, 18, 15, 0))).toBe("2026-11-26_181500");
  });
});
