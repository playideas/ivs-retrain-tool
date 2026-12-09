// 화면 이동, 이동 전 확인(자동 저장 등), 학습 중 잠금 (설계 8.4)
import { create } from "zustand";
import { toast } from "./toast";

export type Tab = "dataset" | "labeling" | "training" | "result";

export type Route =
  | { tab: "dataset"; view: "list" }
  | { tab: "dataset"; view: "detail"; batchId: number }
  | { tab: "labeling"; batchId?: number; imageId?: number }
  | { tab: "training" }
  | { tab: "result" };

/** 화면을 떠나기 전에 실행할 함수. false를 돌려주면 이동을 막는다. */
export type LeaveGuard = () => Promise<boolean>;

interface NavState {
  route: Route;
  trainingRunning: boolean;
  guards: Map<string, LeaveGuard>;
  navigate: (to: Route) => Promise<boolean>;
  setGuard: (id: string, guard: LeaveGuard | null) => void;
  setTrainingRunning: (v: boolean) => void;
  /** 앱 종료 전 확인. true면 닫아도 된다. */
  confirmExit: () => Promise<boolean>;
}

async function runGuards(guards: Map<string, LeaveGuard>): Promise<boolean> {
  for (const g of guards.values()) {
    if (!(await g())) return false;
  }
  return true;
}

export const useNav = create<NavState>((set, get) => ({
  route: { tab: "dataset", view: "list" },
  trainingRunning: false,
  guards: new Map(),

  navigate: async (to) => {
    const { route, trainingRunning, guards } = get();
    if (trainingRunning && to.tab !== route.tab) {
      toast.error("학습 중에는 다른 탭으로 이동할 수 없습니다.");
      return false;
    }
    if (!(await runGuards(guards))) return false;
    set({ route: to });
    return true;
  },

  setGuard: (id, guard) => {
    const guards = new Map(get().guards);
    if (guard) guards.set(id, guard);
    else guards.delete(id);
    set({ guards });
  },

  setTrainingRunning: (v) => set({ trainingRunning: v }),

  confirmExit: async () => {
    if (get().trainingRunning) {
      toast.error("학습 중에는 프로그램을 종료할 수 없습니다.");
      return false;
    }
    return runGuards(get().guards);
  },
}));
