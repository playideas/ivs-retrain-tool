// IVS-TR-01 학습 (설계서 15쪽, 설계 11.3)
// 학습할 모델 · 개소 · 학습 데이터 · [학습 시작] | 학습 진행(최근 1회) · [결과 보기]
import { useEffect, useMemo, useState } from "react";
import { useProfile } from "../../profile/store";
import { errorMessage, ipc, type Site, type TrainingState, type TrainingSummary } from "../../lib/ipc";
import { toast } from "../../app/toast";
import { useNav } from "../../app/store";
import { useTraining } from "./store";

const STATUS_LABEL: Record<TrainingState["status"], string> = {
  idle: "",
  running: "학습 중",
  done: "완료",
  failed: "실패",
  stopped: "중지됨",
};

/** `2026-11-24 13:10:05` → `11-24 13:10` */
export function shortTime(s: string | null): string {
  const m = s ? /^\d{4}-(\d{2}-\d{2})[ T](\d{2}:\d{2})/.exec(s) : null;
  return m ? `${m[1]} ${m[2]}` : (s ?? "");
}

const fmt = (n: number) => n.toLocaleString("ko-KR");

export function TrainingPage() {
  const profile = useProfile();
  const models = useMemo(() => profile.models.filter((m) => m.train != null), [profile]);
  const training = useTraining((s) => s.state);
  const navigate = useNav((s) => s.navigate);
  const [modelKey, setModelKey] = useState("");
  const [sites, setSites] = useState<Site[]>([]);
  const [picked, setPicked] = useState<string[]>([]);
  const [summary, setSummary] = useState<TrainingSummary | null>(null);
  const [starting, setStarting] = useState(false);

  useEffect(() => {
    ipc.listSites().then(setSites, (e) => toast.error(errorMessage(e)));
  }, []);

  useEffect(() => {
    let alive = true;
    ipc.getTrainingSummary(picked).then(
      (s) => alive && setSummary(s),
      (e) => toast.error(errorMessage(e)),
    );
    return () => {
      alive = false;
    };
  }, [picked]);

  const toggleSite = (name: string) =>
    setPicked((p) => (p.includes(name) ? p.filter((x) => x !== name) : [...p, name]));

  const running = training?.status === "running";
  const canStart =
    !!modelKey && !!summary && summary.trainvalImages > 0 && summary.testImages > 0 && !running && !starting;

  const start = async () => {
    setStarting(true);
    try {
      useTraining.getState().set(await ipc.startTraining(modelKey, picked));
    } catch (e) {
      toast.error(errorMessage(e));
    } finally {
      setStarting(false);
    }
  };

  const stop = () => ipc.stopTraining().catch((e) => toast.error(errorMessage(e)));

  return (
    <div className="page">
      <div className="tr-layout">
        <section className="tr-form">
          <div className="tr-row">
            <div className="tr-label">학습할 모델</div>
            <select className="tr-select" value={modelKey} onChange={(e) => setModelKey(e.target.value)} disabled={running}>
              <option value="">모델을 고르세요</option>
              {models.map((m) => (
                <option key={m.key} value={m.key}>
                  {m.label}
                </option>
              ))}
            </select>
          </div>
          <div className="tr-row">
            <div className="tr-label">개소</div>
            <div className="tr-sites">
              {sites.map((s) => (
                <label key={s.id} className="tr-site">
                  <input type="checkbox" checked={picked.includes(s.name)} onChange={() => toggleSite(s.name)} disabled={running} />
                  {s.name}
                </label>
              ))}
            </div>
          </div>
          <div className="tr-row">
            <div className="tr-label">학습 데이터</div>
            <div className="tr-data">
              <div>
                학습·검증 배치 {summary?.trainvalBatches ?? 0}개 · {fmt(summary?.trainvalImages ?? 0)}장 (8:2 자동 분할)
              </div>
              <div>
                테스트 배치 {summary?.testBatches ?? 0}개 · {fmt(summary?.testImages ?? 0)}장
              </div>
            </div>
          </div>
          <div className="tr-row">
            <div className="tr-label" />
            <button className="btn tr-start" onClick={start} disabled={!canStart}>
              학습 시작
            </button>
          </div>
        </section>

        <section className="tr-side">
          <div className="tr-label">학습 진행</div>
          <Progress training={training} onStop={stop} />
          <div className="tr-result">
            <button
              className="btn"
              disabled={!(training?.status === "done" && training.hasResult)}
              onClick={() => navigate({ tab: "result" })}
            >
              결과 보기
            </button>
          </div>
        </section>
      </div>
    </div>
  );
}

function Progress({ training, onStop }: { training: TrainingState | null; onStop: () => void }) {
  if (!training || training.status === "idle") {
    return <div className="tr-progress empty muted">최근 학습이 없습니다.</div>;
  }
  const pct = training.epochs > 0 ? Math.round((training.epoch / training.epochs) * 100) : 0;
  return (
    <div className="tr-progress">
      <div className="tr-progress-head">
        <span className="tr-model">{training.modelLabel ?? training.modelKey}</span>
        <span className={`tr-badge ${training.status}`}>{STATUS_LABEL[training.status]}</span>
      </div>
      <div className="muted">
        {shortTime(training.startedAt)} 시작 · 배치 {training.batchCount}개
      </div>
      <div className="tr-bar" role="progressbar" aria-valuenow={pct} aria-valuemin={0} aria-valuemax={100}>
        <div className="tr-bar-fill" style={{ width: `${pct}%` }} />
      </div>
      <div className="tr-epoch">
        에포크 {training.epoch} / {training.epochs}
      </div>
      {training.status === "running" && (
        <div>
          <button className="btn" onClick={onStop} disabled={training.stopping}>
            중지
          </button>
        </div>
      )}
    </div>
  );
}
