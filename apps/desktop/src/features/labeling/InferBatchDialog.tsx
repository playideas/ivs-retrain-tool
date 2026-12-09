// 전체 추론 (설계 7.5 ⑤): 고른 모델로 배치의 미저장 이미지를 모두 추론해 "추론됨"(검토 대기)으로 남긴다.
import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  errorMessage,
  ipc,
  EV_INFER_FINISHED,
  EV_INFER_PROGRESS,
  type InferBatchFinishedEvent,
  type InferBatchOutcome,
  type InferBatchProgressEvent,
  type PixelBox,
} from "../../lib/ipc";
import { formatCount } from "../../lib/text";

interface Props {
  batchId: number;
  modelLabel: string;
  /** 미저장(라벨 오류 제외) 이미지 수 */
  targetCount: number;
  /** 지금 연 이미지와 화면의 박스 (시작할 때 읽는다) */
  getCurrent: () => { imageId: number; boxes: PixelBox[] } | null;
  /** 닫을 때. 실행했으면 결과(중지 포함), 오류였거나 실행 안 했으면 null */
  onClose: (outcome: InferBatchOutcome | null, ran: boolean) => void;
}

type Phase =
  | { kind: "confirm" }
  | { kind: "running"; done: number; total: number; cancelling: boolean }
  | { kind: "done"; outcome: InferBatchOutcome }
  | { kind: "error"; message: string };

const SKIP_SHOW = 5;

export function InferBatchDialog({ batchId, modelLabel, targetCount, getCurrent, onClose }: Props) {
  const [phase, setPhase] = useState<Phase>({ kind: "confirm" });
  const jobRef = useRef<number | null>(null);
  // invoke가 돌아오기 전에 끝날 수 있으므로 이벤트를 먼저 받아 둔다
  const early = useRef(new Map<number, InferBatchFinishedEvent>());

  useEffect(() => {
    const finish = (e: InferBatchFinishedEvent) => {
      if (e.outcome) setPhase({ kind: "done", outcome: e.outcome });
      else setPhase({ kind: "error", message: e.error ? errorMessage(e.error) : "전체 추론에 실패했습니다." });
    };
    const un1 = listen<InferBatchProgressEvent>(EV_INFER_PROGRESS, (e) => {
      if (e.payload.jobId !== jobRef.current) return;
      setPhase((p) => (p.kind === "running" ? { ...p, done: e.payload.done, total: e.payload.total } : p));
    });
    const un2 = listen<InferBatchFinishedEvent>(EV_INFER_FINISHED, (e) => {
      if (e.payload.jobId === jobRef.current) finish(e.payload);
      else early.current.set(e.payload.jobId, e.payload);
    });
    return () => {
      un1.then((f) => f());
      un2.then((f) => f());
    };
  }, []);

  const start = async () => {
    setPhase({ kind: "running", done: 0, total: targetCount, cancelling: false });
    try {
      const id = await ipc.startInferBatch(batchId, getCurrent());
      jobRef.current = id;
      const done = early.current.get(id);
      if (done) {
        if (done.outcome) setPhase({ kind: "done", outcome: done.outcome });
        else setPhase({ kind: "error", message: done.error ? errorMessage(done.error) : "전체 추론에 실패했습니다." });
      }
    } catch (e) {
      setPhase({ kind: "error", message: errorMessage(e) });
    }
  };

  const cancel = () => {
    if (jobRef.current === null) return;
    setPhase((p) => (p.kind === "running" ? { ...p, cancelling: true } : p));
    ipc.cancelInferBatch(jobRef.current).catch(() => {});
  };

  const running = phase.kind === "running";
  return (
    <div className="modal-backdrop">
      <div className="modal infer-dialog">
        <div className="modal-head">
          <h3>전체 추론</h3>
          <button
            className="icon-btn"
            onClick={() => onClose(phase.kind === "done" ? phase.outcome : null, phase.kind !== "confirm")}
            disabled={running}
            title="닫기"
          >
            ✕
          </button>
        </div>

        <div className="modal-body">
          {phase.kind === "confirm" && (
            <>
              <p>
                <b>{modelLabel}</b> 모델로 아직 저장하지 않은 이미지 <b>{formatCount(targetCount)}장</b>을 추론합니다.
              </p>
              <ul className="infer-notes">
                <li>저장된 이미지는 건드리지 않습니다.</li>
                <li>결과는 바로 저장되지 않고 파일 목록에 "추론됨"으로 표시됩니다. 이미지를 열어 확인하고 넘기면 저장됩니다.</li>
                <li>셀 박스·팔레트 박스가 필요한 모델은 그 박스가 1개 있는 이미지만 추론합니다.</li>
              </ul>
            </>
          )}

          {running && (
            <div className="progress-line">
              <div className="progress">
                <div className="progress-bar" style={{ width: `${phase.total ? (phase.done / phase.total) * 100 : 0}%` }} />
              </div>
              <span className="mono">
                {formatCount(phase.done)} / {formatCount(phase.total)}
              </span>
            </div>
          )}

          {phase.kind === "done" && <Summary o={phase.outcome} />}

          {phase.kind === "error" && <p className="text-danger">{phase.message}</p>}
        </div>

        <div className="modal-foot">
          {phase.kind === "confirm" && (
            <>
              <button className="btn" onClick={() => onClose(null, false)}>
                취소
              </button>
              <button className="btn primary" onClick={start} disabled={targetCount === 0}>
                실행
              </button>
            </>
          )}
          {running && (
            <button className="btn" onClick={cancel} disabled={phase.cancelling}>
              {phase.cancelling ? "중지하는 중…" : "중지"}
            </button>
          )}
          {(phase.kind === "done" || phase.kind === "error") && (
            <button className="btn primary" onClick={() => onClose(phase.kind === "done" ? phase.outcome : null, true)}>
              닫기
            </button>
          )}
        </div>
      </div>
    </div>
  );
}

function Summary({ o }: { o: InferBatchOutcome }) {
  return (
    <>
      <p>
        {o.cancelled ? "중지했습니다. " : "끝났습니다. "}
        {formatCount(o.total)}장 중 {formatCount(o.done)}장을 처리했습니다.
      </p>
      <ul className="infer-notes">
        <li>
          박스가 나온 이미지 {formatCount(o.withBoxes)}장 (박스 {formatCount(o.boxCount)}개)
        </li>
        <li>검출이 없던 이미지 {formatCount(o.empty)}장 — 이것도 "추론됨"으로 남으니 열어서 확인하세요.</li>
        {o.skipped.length > 0 && (
          <li>
            건너뛴 이미지 {formatCount(o.skipped.length)}장
            <ul>
              {o.skipped.slice(0, SKIP_SHOW).map((s) => (
                <li key={s.fileName} className="muted">
                  {s.fileName}: {s.message}
                </li>
              ))}
              {o.skipped.length > SKIP_SHOW && <li className="muted">외 {formatCount(o.skipped.length - SKIP_SHOW)}장</li>}
            </ul>
          </li>
        )}
      </ul>
    </>
  );
}
