import { create } from "zustand";

type Kind = "info" | "success" | "error";

interface Toast {
  id: number;
  kind: Kind;
  text: string;
}

interface ToastState {
  items: Toast[];
  push: (kind: Kind, text: string) => void;
  remove: (id: number) => void;
}

let seq = 0;

const useToasts = create<ToastState>((set, get) => ({
  items: [],
  push: (kind, text) => {
    const id = ++seq;
    set({ items: [...get().items, { id, kind, text }] });
    setTimeout(() => get().remove(id), kind === "error" ? 7000 : 4000);
  },
  remove: (id) => set({ items: get().items.filter((t) => t.id !== id) }),
}));

export const toast = {
  info: (t: string) => useToasts.getState().push("info", t),
  success: (t: string) => useToasts.getState().push("success", t),
  error: (t: string) => useToasts.getState().push("error", t),
};

export function Toasts() {
  const items = useToasts((s) => s.items);
  const remove = useToasts((s) => s.remove);
  return (
    <div className="toasts">
      {items.map((t) => (
        <div key={t.id} className={`toast toast-${t.kind}`} onClick={() => remove(t.id)}>
          {t.text}
        </div>
      ))}
    </div>
  );
}
