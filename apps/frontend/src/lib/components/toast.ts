import { writable } from "svelte/store";

export interface Toast {
  id: number;
  kind: "info" | "error" | "success";
  message: string;
}

const store = writable<Toast[]>([]);
let next = 1;

const push = (kind: Toast["kind"], message: string, ttl = 4000) => {
  const id = next++;
  store.update((list) => [...list.slice(-4), { id, kind, message }]);
  setTimeout(() => store.update((list) => list.filter((t) => t.id !== id)), ttl);
};

export const toasts = { subscribe: store.subscribe };
export const toast = {
  info: (m: string) => push("info", m),
  success: (m: string) => push("success", m),
  error: (m: string) => push("error", m, 6000),
  dismiss: (id: number) => store.update((list) => list.filter((t) => t.id !== id))
};
