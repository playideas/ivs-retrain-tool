// 학습 상태: Rust가 바뀔 때마다 training-state 이벤트를 보낸다. 학습 중이면 탭 이동·종료를 막는다(설계 8.4).
import { listen } from "@tauri-apps/api/event";
import { create } from "zustand";
import { EV_TRAINING_STATE, ipc, type TrainingState } from "../../lib/ipc";
import { useNav } from "../../app/store";

interface Store {
  state: TrainingState | null;
  set: (s: TrainingState) => void;
}

export const useTraining = create<Store>((set) => ({
  state: null,
  set: (state) => {
    set({ state });
    useNav.getState().setTrainingRunning(state.status === "running");
  },
}));

let subscribed = false;
/** 앱 시작 때 한 번 (App) */
export function subscribeTraining() {
  if (subscribed) return;
  subscribed = true;
  listen<TrainingState>(EV_TRAINING_STATE, (e) => useTraining.getState().set(e.payload));
  ipc.getTrainingState().then((s) => useTraining.getState().set(s), () => {});
}
