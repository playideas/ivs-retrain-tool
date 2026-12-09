// 메모 입력: 40자 초과를 입력 단계에서 막는다(설계 7.2, 8.5). 한글 IME 조합 중에는 자르지 않는다.
import { forwardRef, useRef, type InputHTMLAttributes } from "react";
import { MEMO_MAX, charCount, clampMemo } from "../../lib/text";

type Props = Omit<InputHTMLAttributes<HTMLInputElement>, "value" | "onChange"> & {
  value: string;
  onChange: (v: string) => void;
  showCount?: boolean;
};

export const MemoInput = forwardRef<HTMLInputElement, Props>(function MemoInput(
  { value, onChange, showCount = false, className, ...rest },
  ref,
) {
  const composing = useRef(false);
  const n = charCount(value);
  return (
    <span className={`memo-input ${className ?? ""}`}>
      <input
        ref={ref}
        {...rest}
        value={value}
        onChange={(e) => onChange(composing.current ? e.target.value : clampMemo(e.target.value))}
        onCompositionStart={() => (composing.current = true)}
        onCompositionEnd={(e) => {
          composing.current = false;
          onChange(clampMemo(e.currentTarget.value));
        }}
      />
      {showCount && <span className={`memo-count ${n > MEMO_MAX ? "over" : ""}`}>{n}/{MEMO_MAX}</span>}
    </span>
  );
});
