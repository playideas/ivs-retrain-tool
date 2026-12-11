import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { useAppInfo } from "../profile/store";
import { EV_CLOSE_REQUESTED, errorMessage, ipc } from "../lib/ipc";
import { useNav, type Tab } from "./store";
import { Toasts, toast } from "./toast";
import { ShortcutPrompt } from "./ShortcutPrompt";
import { DatasetList } from "../features/dataset/DatasetList";
import { BatchDetail } from "../features/dataset/BatchDetail";
import { LabelingPage } from "../features/labeling/LabelingPage";
import { TrainingPage } from "../features/training/TrainingPage";
import { subscribeTraining } from "../features/training/store";
import { ResultPage } from "../features/result/ResultPage";

const TABS: { key: Tab; label: string }[] = [
  { key: "dataset", label: "데이터셋" },
  { key: "labeling", label: "라벨링" },
  { key: "training", label: "학습" },
  { key: "result", label: "결과" },
];

export function App() {
  const info = useAppInfo((s) => s.info);
  const load = useAppInfo((s) => s.load);
  const [loadError, setLoadError] = useState<string | null>(null);

  useEffect(() => {
    load().catch((e) => setLoadError(errorMessage(e)));
    subscribeTraining();
  }, [load]);

  // 창 닫기: 학습 잠금 확인 → 자동 저장 → 종료 (8.4)
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    listen(EV_CLOSE_REQUESTED, async () => {
      try {
        if (await useNav.getState().confirmExit()) await ipc.exitApp();
      } catch (e) {
        toast.error(errorMessage(e));
      }
    }).then((u) => {
      unlisten = u;
      ipc.frontendReady();
    });
    return () => unlisten?.();
  }, []);

  if (loadError) return <div className="fatal">프로그램을 시작할 수 없습니다: {loadError}</div>;
  if (!info) return <div className="fatal">불러오는 중…</div>;
  return (
    <div className="app">
      <TopBar productName={info.profile.productName} />
      <main className="main">
        <Page />
      </main>
      <ShortcutPrompt />
      <Toasts />
    </div>
  );
}

function TopBar({ productName }: { productName: string }) {
  const route = useNav((s) => s.route);
  const navigate = useNav((s) => s.navigate);
  const go = (tab: Tab) => {
    if (tab === route.tab && tab !== "dataset") return;
    if (tab === "dataset") navigate({ tab: "dataset", view: "list" });
    else if (tab === "labeling") navigate({ tab: "labeling" });
    else navigate({ tab });
  };
  return (
    <header className="topbar">
      <div className="brand">{productName}</div>
      <nav className="tabs">
        {TABS.map((t) => (
          <button key={t.key} className={`tab ${route.tab === t.key ? "active" : ""}`} onClick={() => go(t.key)}>
            {t.label}
          </button>
        ))}
      </nav>
    </header>
  );
}

function Page() {
  const route = useNav((s) => s.route);
  switch (route.tab) {
    case "dataset":
      return route.view === "list" ? <DatasetList /> : <BatchDetail key={route.batchId} batchId={route.batchId} />;
    case "labeling":
      return <LabelingPage key={`${route.batchId ?? ""}-${route.imageId ?? ""}`} batchId={route.batchId} imageId={route.imageId} />;
    case "training":
      return <TrainingPage />;
    case "result":
      return <ResultPage />;
  }
}
