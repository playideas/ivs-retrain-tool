import { describe, expect, it } from "vitest";
import { keyCode } from "./keys";

describe("keyCode", () => {
  it("물리 키 코드가 있으면 그대로", () => {
    expect(keyCode({ code: "KeyW", keyCode: 229 })).toBe("KeyW");
  });
  it("스캔 코드 없는 입력은 keyCode로 보완", () => {
    expect(keyCode({ code: "", keyCode: 87 })).toBe("KeyW");
    expect(keyCode({ code: "", keyCode: 50 })).toBe("Digit2");
    expect(keyCode({ code: "", keyCode: 99 })).toBe("Numpad3");
    expect(keyCode({ code: "", keyCode: 27 })).toBe("Escape");
    expect(keyCode({ code: "", keyCode: 0 })).toBe("");
  });
});
