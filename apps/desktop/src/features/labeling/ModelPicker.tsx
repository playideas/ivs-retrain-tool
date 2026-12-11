// 모델 선택 (설계 7.5 ⑤): 이름 · 학습 일시 · 구분 · 설명만 보여준다. 경로·파일명은 어디에도 표시하지 않는다.
//
// 2026-12-11 사용자 요청으로 바꾼 구조:
// - 왼쪽 칸: 모델 종류(프로파일 models 순서). 고르면 오른쪽 칸에 그 종류의 버전(기본 제공 + 학습, 최신순)이 열린다.
// - 오른쪽 칸에서 버전을 골라야 적용된다. 최근 학습 모델이 저절로 쓰이지 않는다.
// - 고른 버전은 그 종류의 기본값이 되어 다음에 열면 "기본"으로 표시된다(고른 적이 없으면 기본 제공 모델).
// - 버전마다 [정보]로 언제 어떤 데이터로 학습했는지 본다.
import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { create } from "zustand";
import {
  errorMessage,
  ipc,
  EV_MODEL_STATE,
  type ModelEntry,
  type ModelGroup,
  type ModelInfo,
  type ModelState,
  type TrainBatchInfo,
} from "../../lib/ipc";
import { formatCount } from "../../lib/text";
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

/** [모델 추론]을 못 쓰는 사유 (null이면 사용 가능). 배치 개소와 상관없이 고른 모델을 쓴다 */
export function inferBlockReason(s: ModelState | null): string | null {
  if (!s) return "모델 상태를 확인하는 중입니다.";
  if (!s.selected) return "모델을 선택하세요.";
  if (s.load === "loading") return "모델을 불러오는 중입니다.";
  if (s.worker.state === "starting") return s.worker.reason ?? "추론 엔진을 시작하는 중입니다.";
  if (!s.canInfer) return s.reason ?? "모델 추론을 쓸 수 없습니다.";
  return null;
}

/** 왼쪽 칸 한 줄의 보조 문구: 기본 버전의 일시·구분 */
function groupSub(g: ModelGroup): string {
  const d = g.versions.find((v) => v.id === g.defaultId);
  if (!d) return "모델 없음";
  return `기본: ${formatTrainedAt(d.trainedAt)} · ${SOURCE_LABEL[d.source]}`;
}

/** 이 도구의 모델을 개소와 상관없이 전부 보여준다 */
export function ModelPicker() {
  const state = useModelState((s) => s.state);
  const [open, setOpen] = useState(false);
  const [groups, setGroups] = useState<ModelGroup[] | null>(null);
  const [activeKey, setActiveKey] = useState<string | null>(null);
  const [infoId, setInfoId] = useState<string | null>(null);
  const wrapRef = useRef<HTMLDivElement>(null);
  const infoOpen = useRef(false);
  infoOpen.current = infoId !== null;

  useEffect(subscribe, []);

  const sel = state?.selected;

  useEffect(() => {
    if (!open) return;
    setGroups(null);
    setActiveKey(sel?.modelKey ?? null);
    ipc.listModelGroups().then(setGroups, (e) => {
      toast.error(errorMessage(e));
      setGroups([]);
    });
    const onDown = (e: MouseEvent) => {
      if (wrapRef.current && !wrapRef.current.contains(e.target as Node)) setOpen(false);
    };
    const onKey = (e: KeyboardEvent) => {
      // 정보 창이 열려 있으면 정보 창이 먼저 닫힌다
      if (e.key === "Escape" && !infoOpen.current) {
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
    // 열 때 한 번만: sel이 바뀌어도 메뉴를 다시 읽지 않는다
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);

  const choose = (id: string | null) => {
    setOpen(false);
    if (id === (sel?.id ?? null)) return;
    ipc.selectModel(id).catch((e) => toast.error(errorMessage(e)));
  };

  const loading = state?.load === "loading";
  const active = groups?.find((g) => g.key === activeKey) ?? null;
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
        <div className="model-menu two-pane" role="dialog" aria-label="모델 선택">
          <div className="mm-groups" role="listbox" aria-label="모델 종류">
            {groups === null && <div className="model-empty">불러오는 중…</div>}
            {groups?.length === 0 && <div className="model-empty">사용할 수 있는 모델이 없습니다.</div>}
            {groups?.map((g) => (
              <button
                key={g.key}
                className={`model-item mm-group ${g.key === activeKey ? "active" : ""} ${g.key === sel?.modelKey ? "on" : ""}`}
                onMouseEnter={() => setActiveKey(g.key)}
                onClick={() => setActiveKey(g.key)}
              >
                <div className="model-item-top">
                  <span className="model-name">{g.label}</span>
                  <span className="mm-arrow">▸</span>
                </div>
                <div className="model-item-sub">{groupSub(g)}</div>
              </button>
            ))}
            {sel && (
              <button className="model-item clear" onClick={() => choose(null)}>
                선택 해제
              </button>
            )}
          </div>
          <div className="mm-versions" role="listbox" aria-label="버전">
            {!active ? (
              <div className="model-empty">왼쪽에서 모델을 고르면 버전이 여기에 나옵니다.</div>
            ) : (
              <>
                <div className="mm-head">{active.label} · 버전 {active.versions.length}개</div>
                {active.versions.length === 0 && <div className="model-empty">사용할 수 있는 모델이 없습니다.</div>}
                {active.versions.map((v) => (
                  <div key={v.id} className={`model-item mm-version ${v.id === sel?.id ? "on" : ""}`}>
                    <button className="mm-pick" onClick={() => choose(v.id)} title="이 버전으로 추론합니다">
                      <div className="model-item-top">
                        <span className="model-name">{formatTrainedAt(v.trainedAt)}</span>
                        <span className={`tag ${v.source}`}>{SOURCE_LABEL[v.source]}</span>
                        {v.id === active.defaultId && <span className="tag default">기본</span>}
                        {v.id === sel?.id && <span className="tag using">사용 중</span>}
                      </div>
                      {v.description && <div className="model-item-sub">{v.description}</div>}
                    </button>
                    <button className="btn small mm-info" onClick={() => setInfoId(v.id)}>
                      정보
                    </button>
                  </div>
                ))}
              </>
            )}
          </div>
        </div>
      )}
      {infoId && <ModelInfoDialog id={infoId} onClose={() => setInfoId(null)} />}
    </div>
  );
}

/** 정보 보기: 언제 어떤 데이터로 학습했는지 (경로는 보이지 않는다. 원본 폴더는 이름만) */
function ModelInfoDialog({ id, onClose }: { id: string; onClose: () => void }) {
  const [info, setInfo] = useState<ModelInfo | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    ipc.getModelInfo(id).then(setInfo, (e) => setError(errorMessage(e)));
  }, [id]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        onClose();
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [onClose]);

  return (
    <div className="modal-backdrop" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="modal model-info" role="dialog" aria-label="모델 정보">
        <div className="modal-head">
          <h3>{info ? `${info.label} 정보` : "모델 정보"}</h3>
        </div>
        <div className="modal-body">
          {error && <div className="model-empty">{error}</div>}
          {!info && !error && <div className="model-empty">불러오는 중…</div>}
          {info && (
            <>
              <dl className="mi-props">
                <dt>구분</dt>
                <dd>{SOURCE_LABEL[info.source]}</dd>
                <dt>학습 일시</dt>
                <dd>{formatTrainedAt(info.trainedAt)}</dd>
                {info.sites.length > 0 && (
                  <>
                    <dt>개소</dt>
                    <dd>{info.sites.join(", ")}</dd>
                  </>
                )}
                {info.description && (
                  <>
                    <dt>설명</dt>
                    <dd>{info.description}</dd>
                  </>
                )}
              </dl>
              {info.trainval.length === 0 && info.test.length === 0 ? (
                <div className="model-empty">
                  {info.source === "bundled" ? "기본 제공 모델이라 학습 데이터 기록이 없습니다." : "학습 데이터 기록이 없습니다."}
                </div>
              ) : (
                <>
                  <BatchTable title="학습·검증 데이터" rows={info.trainval} />
                  <BatchTable title="테스트 데이터" rows={info.test} />
                </>
              )}
            </>
          )}
        </div>
        <div className="modal-foot">
          <button className="btn" onClick={onClose}>
            닫기
          </button>
        </div>
      </div>
    </div>
  );
}

function BatchTable({ title, rows }: { title: string; rows: TrainBatchInfo[] }) {
  const counted = rows.every((r) => r.images !== null);
  const total = rows.reduce((n, r) => n + (r.images ?? 0), 0);
  return (
    <section className="mi-section">
      <div className="mi-title">
        {title}
        <span className="muted">
          {" "}
          · 배치 {rows.length}개{counted && rows.length > 0 ? ` · ${formatCount(total)}장` : ""}
        </span>
      </div>
      {rows.length === 0 ? (
        <div className="muted">없음</div>
      ) : (
        <table className="table mi-table">
          <thead>
            <tr>
              <th>배치 이름</th>
              <th>원본 폴더명</th>
              <th>개소</th>
              <th className="num">이미지</th>
            </tr>
          </thead>
          <tbody>
            {rows.map((r) => (
              <tr key={r.name}>
                <td className="mono">{r.name}</td>
                <td className="ellipsis" title={r.sourceFolder ?? undefined}>
                  {r.sourceFolder ?? "—"}
                </td>
                <td>{r.site ?? "—"}</td>
                <td className="num">{r.images === null ? "—" : formatCount(r.images)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </section>
  );
}
