import { env } from "$env/dynamic/public";

const fromWindow = (port: number, ws = false) => {
  if (typeof window === "undefined") return `${ws ? "ws" : "http"}://localhost:${port}`;
  const secure = window.location.protocol === "https:";
  const scheme = ws ? (secure ? "wss" : "ws") : secure ? "https" : "http";
  return `${scheme}://${window.location.hostname}:${port}`;
};

/** API origin (PUBLIC_API_BASE), defaulting to the current host on port 3000. */
export const apiBase = () => (env.PUBLIC_API_BASE || fromWindow(3000)).replace(/\/$/, "");

/** Sync WebSocket origin (PUBLIC_SYNC_URL), defaulting to the current host on port 3001. */
export const syncBase = () => (env.PUBLIC_SYNC_URL || fromWindow(3001, true)).replace(/\/$/, "");
