import { writable, get } from "svelte/store";
import { authApi, type User } from "../api";
import { api, type TokenResponse } from "../api/client";
import { tokenStore } from "./auth";

export interface SessionState {
  user: User | null;
  status: "unknown" | "authenticated" | "anonymous";
  /** True when the server was unreachable and we're running from the cached session. */
  offline?: boolean;
}

export const session = writable<SessionState>({ user: null, status: "unknown" });

const USER_KEY = "leyra:user";
const cacheUser = (user: User | null) => {
  try {
    if (user) localStorage.setItem(USER_KEY, JSON.stringify(user));
    else localStorage.removeItem(USER_KEY);
  } catch {
    // storage unavailable
  }
};
const cachedUser = (): User | null => {
  try {
    const raw = localStorage.getItem(USER_KEY);
    return raw ? (JSON.parse(raw) as User) : null;
  } catch {
    return null;
  }
};

const REFRESH_MARGIN_MS = 60_000;
let refreshTimer: ReturnType<typeof setTimeout> | null = null;

const scheduleRefresh = (expiresInSeconds: number) => {
  if (refreshTimer) clearTimeout(refreshTimer);
  if (typeof window === "undefined") return;
  refreshTimer = setTimeout(() => void restoreSession(true), Math.max(5_000, expiresInSeconds * 1000 - REFRESH_MARGIN_MS));
};

export const applyTokens = (tokens: TokenResponse) => {
  tokenStore.set(tokens.token);
  cacheUser(tokens.user);
  session.set({ user: tokens.user, status: "authenticated" });
  scheduleRefresh(tokens.expiresIn);
};

let restoring: Promise<SessionState> | null = null;

/** Restores the session from the httpOnly refresh cookie (called on app start and before token expiry). */
export const restoreSession = (force = false): Promise<SessionState> => {
  const current = get(session);
  if (!force && current.status === "authenticated" && tokenStore.get()) return Promise.resolve(current);
  restoring ??= (async () => {
    const refreshed = await api.refresh();
    if (refreshed && refreshed !== "offline") applyTokens(refreshed);
    else if (refreshed === "offline" && cachedUser()) {
      // Offline-first: keep working from cached data; retry the refresh when connectivity returns.
      session.set({ user: cachedUser(), status: "authenticated", offline: true });
      if (typeof window !== "undefined") window.addEventListener("online", () => void restoreSession(true), { once: true });
    } else {
      cacheUser(null);
      session.set({ user: null, status: "anonymous" });
    }
    return get(session);
  })().finally(() => (restoring = null));
  return restoring;
};

export const logout = async () => {
  try {
    await authApi.logout();
  } finally {
    tokenStore.set(null);
    cacheUser(null);
    if (refreshTimer) clearTimeout(refreshTimer);
    session.set({ user: null, status: "anonymous" });
  }
};

/** Access token for WebSocket connections; refreshes the session when the in-memory token is gone. */
export const getAccessToken = async (): Promise<string | null> => {
  if (tokenStore.get()) return tokenStore.get();
  await restoreSession(true);
  return tokenStore.get();
};
