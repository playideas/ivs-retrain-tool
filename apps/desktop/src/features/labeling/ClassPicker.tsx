// 클래스 선택 팝업 (설계 7.5 ②): 프로파일 클래스 목록, 숫자키 1~N, 직전 클래스 미리 선택, Esc 취소
import { useEffect, useState } from "react";
import type { ClassDef } from "../../profile/types";
import type { Point } from "../../canvas/geometry";
import { keyCode } from "../../lib/keys";

interface Props {
  classes: ClassDef[];
  initial: number;
  pos: Point;
  onPick: (classId: number) => void;
  onCancel: () => void;
}

export function ClassPicker({ classes, initial, pos, onPick, onCancel }: Props) {
  const [hl, setHl] = useState(Math.min(Math.max(initial, 0), classes.length - 1));

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      // 팝업이 열려 있는 동안 다른 단축키가 먹지 않게 한다
      e.stopPropagation();
      e.preventDefault();
      const m = /^(?:Digit|Numpad)([1-9])$/.exec(keyCode(e));
      if (m) {
        const i = Number(m[1]) - 1;
        if (i < classes.length) onPick(i);
      } else if (keyCode(e) === "ArrowDown") setHl((h) => (h + 1) % classes.length);
      else if (keyCode(e) === "ArrowUp") setHl((h) => (h - 1 + classes.length) % classes.length);
      else if (keyCode(e) === "Enter" || keyCode(e) === "NumpadEnter") onPick(hl);
      else if (keyCode(e) === "Escape") onCancel();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [classes.length, hl, onPick, onCancel]);

  const width = 220;
  const height = classes.length * 36 + 44;
  const left = Math.min(pos.x + 8, window.innerWidth - width - 8);
  const top = Math.min(pos.y + 8, window.innerHeight - height - 8);

  return (
    <div className="popup-backdrop" onMouseDown={onCancel} onContextMenu={(e) => e.preventDefault()}>
      <div className="class-picker" style={{ left, top, width }} onMouseDown={(e) => e.stopPropagation()}>
        <div className="class-picker-title">클래스 선택</div>
        {classes.map((c, i) => (
          <button key={c.key} className={`class-item ${i === hl ? "hl" : ""}`} onMouseEnter={() => setHl(i)} onClick={() => onPick(i)}>
            <span className="kbd">{i + 1}</span>
            <span className="swatch" style={{ background: c.color }} />
            {c.label}
          </button>
        ))}
      </div>
    </div>
  );
}

interface MenuProps {
  pos: Point;
  items: { label: string; onClick: () => void; danger?: boolean }[];
  onClose: () => void;
}

/** 우클릭 메뉴 */
export function ContextMenu({ pos, items, onClose }: MenuProps) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (keyCode(e) === "Escape") {
        e.stopPropagation();
        onClose();
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [onClose]);
  const left = Math.min(pos.x, window.innerWidth - 168);
  const top = Math.min(pos.y, window.innerHeight - items.length * 34 - 12);
  return (
    <div
      className="popup-backdrop"
      onMouseDown={onClose}
      onContextMenu={(e) => {
        e.preventDefault();
        onClose();
      }}
    >
      <div className="context-menu" style={{ left, top }} onMouseDown={(e) => e.stopPropagation()}>
        {items.map((it) => (
          <button
            key={it.label}
            className={`menu-item ${it.danger ? "danger" : ""}`}
            onClick={() => {
              onClose();
              it.onClick();
            }}
          >
            {it.label}
          </button>
        ))}
      </div>
    </div>
  );
}
