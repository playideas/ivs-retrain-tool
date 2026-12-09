import { create } from "zustand";
import { ipc, type AppInfo } from "../lib/ipc";
import type { Profile } from "./types";

interface AppInfoState {
  info: AppInfo | null;
  load: () => Promise<void>;
}

export const useAppInfo = create<AppInfoState>((set) => ({
  info: null,
  load: async () => set({ info: await ipc.getAppInfo() }),
}));

/** 로드된 뒤에만 쓰는 화면에서 프로파일을 꺼낸다. */
export function useProfile(): Profile {
  const info = useAppInfo((s) => s.info);
  if (!info) throw new Error("프로파일이 아직 로드되지 않았습니다.");
  return info.profile;
}
