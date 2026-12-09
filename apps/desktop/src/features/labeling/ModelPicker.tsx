// 모델 선택 (설계 7.5 ⑤): 이름 · 학습 일시 · 구분 · 설명만 보여준다. 경로·파일명은 어디에도 표시하지 않는다.
import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { create } from "zustand";
import { errorMessage, ipc, EV_MODEL_STATE, type ModelEntry, type ModelState } from "../../lib/ipc";
import { toast } from "../../app/toast";

/** `2026-11-20T14:02:15` → `2026-11-20 14:02` */
export function formatTrainedAt(s: string): string {
  const m = /^(\d{4}-\d{2}-\d{2})[T ](\d{2}:\d{2})/.exec(s);
  return m ? `${m[1]} ${m[2]}` : s;
}

const SOURCE_LABEL: Record<ModelEntry["source"], string> = { bundled: "기본 제공", trained: "학습" };

// 모델 상태: Rust가 바뀔 때마다 model-state 이벤트를 보낸다
interface Store {
  state: ModelState | null;
  set: (s: ModelState) => void;
}
export const useModelState = create<Store>((set) => ({ state: null, set: (state) => set({ state }) }));
let subscribed = false;
function subscribe() {
  if (subscribed) return;
  subscribed = true;
  listen<ModelState>(EV_MODEL_STATE, (e) => useModelState.getState().set(e.payload));
  ipc.getModelState().then((s) => useModelState.getState().set(s), () => {});
}

/** [모델 추론]을 못 쓰는 사유 (null이면 사용 가능). site: 연 배치의 개소 */
export function inferBlockReason(s: ModelState | null, site?: string): string | null {
  if (!s) return "모델 상태를 확인하는 중입니다.";
  if (!s.selected) return "모델을 선택하세요.";
  if (site && s.selected.site && s.selected.site !== site) return `이 배치의 개소(${site})용 모델이 아닙니다. 모델을 다시 고르세요.`;
  if (s.load === "loading") return "모델을 불러오는 중입니다.";
  if (s.worker.state === "starting") return "추론 엔진을 시작하는 중입니다.";
  if (!s.canInfer) return s.reason ?? "모델 추론을 쓸 수 없습니다.";
  return null;
}

/** site: 연 배치의 개소. 그 개소용 모델(개소가 없는 모델 포함)만 보여준다 */
export function ModelPicker({ site }: { site?: string }) {
  const state = useModelState((s) => s.state);
  const [open, setOpen] = useState(false);
  const [models, setModels] = useState<ModelEntry[] | null>(null);
  const wrapRef = useRef<HTMLDivElement>(null);

  useEffect(subscribe, []);

  useEffect(() => {
    if (!open) return;
    setModels(null);
    ipc.listModels(site).then(setModels, (e) => {
      toast.error(errorMessage(e));
      setModels([]);
    });
    const onDown = (e: MouseEvent) => {
      if (wrapRef.current && !wrapRef.current.contains(e.target as Node)) setOpen(false);
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        setOpen(false);
      }
    };
    window.addEventListener("mousedown", onDown);
    window.addEventListener("keydown", onKey, true);
    return () => {
      window.removeEventListener("mousedown", onDown);
      window.removeEventListener("keydown", onKey, true);
    };
  }, [open, site]);

  const choose = (id: string | null) => {
    setOpen(false);
    if (id === (state?.selected?.id ?? null)) return;
    ipc.selectModel(id).catch((e) => toast.error(errorMessage(e)));
  };

  const sel = state?.selected;
  const loading = state?.load === "loading";
  return (
    <div className="model-picker" ref={wrapRef}>
      <button className={`model-field ${sel ? "chosen" : ""}`} onClick={() => setOpen((o) => !o)} title={sel?.description ?? undefined}>
        {sel ? (
          <>
            <span className="model-name">{sel.label}</span>
            <span className="model-date">{loading ? "불러오는 중…" : formatTrainedAt(sel.trainedAt)}</span>
          </>
        ) : (
          <span className="model-name">모델 선택</span>
        )}
        <span className="caret">▾</span>
      </button>
      {open && (
        <div className="model-menu" role="listbox">
          {models === null && <div className="model-empty">불러오는 중…</div>}
          {models?.length === 0 && <div className="model-empty">사용할 수 있는 모델이 없습니다.</div>}
          {models?.map((m) => (
            <button key={m.id} className={`model-item ${m.id === sel?.id ? "on" : ""}`} onClick={() => choose(m.id)}>
              <div className="model-item-top">
                <span className="model-name">{m.label}</span>
                <span className={`tag ${m.source}`}>{SOURCE_LABEL[m.source]}</span>
              </div>
              <div className="model-item-sub">
                {formatTrainedAt(m.trainedAt)}
                {m.description ? ` · ${m.description}` : ""}
              </div>
            </button>
          ))}
          {sel && (
            <button className="model-item clear" onClick={() => choose(null)}>
              선택 해제
            </button>
          )}
        </div>
      )}
    </div>
  );
}
