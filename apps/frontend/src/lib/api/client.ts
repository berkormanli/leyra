import { apiBase } from "../config";
import { tokenStore } from "../stores/auth";

export class ApiError extends Error {
  constructor(
    public status: number,
    public code: string,
    message: string,
    public details?: unknown
  ) {
    super(message);
  }
}

export interface ApiClientConfig {
  baseUrl?: string;
  fetch?: typeof fetch;
  onUnauthorized?: () => void;
}

export interface RequestOptions extends Omit<RequestInit, "body"> {
  body?: unknown;
  /** Skip the automatic refresh-and-retry on 401. */
  noRefresh?: boolean;
  raw?: boolean;
}

export interface TokenResponse {
  token: string;
  expiresIn: number;
  user: { id: string; email: string; name: string | null };
}

/**
 * Client SDK: sends the in-memory access token as a Bearer header, includes cookies, marks requests
 * with `x-leyra-client` (CSRF guard for cookie auth) and transparently refreshes once on 401.
 */
export const createApiClient = (config: ApiClientConfig = {}) => {
  const doFetch = config.fetch ?? ((input: RequestInfo | URL, init?: RequestInit) => fetch(input, init));
  const base = () => config.baseUrl ?? apiBase();
  let refreshing: Promise<TokenResponse | null | "offline"> | null = null;

  const refresh = () => {
    refreshing ??= (async () => {
      try {
        const res = await doFetch(`${base()}/api/v1/auth/refresh`, {
          method: "POST",
          credentials: "include",
          headers: { "x-leyra-client": "web" }
        });
        if (!res.ok) {
          tokenStore.set(null);
          return null;
        }
        const data = (await res.json()) as TokenResponse;
        tokenStore.set(data.token);
        return data;
      } catch {
        // Network failure (offline / server down) — distinct from an invalid session.
        return "offline" as const;
      } finally {
        setTimeout(() => (refreshing = null), 0);
      }
    })();
    return refreshing;
  };

  const send = (path: string, opts: RequestOptions) => {
    const headers = new Headers(opts.headers ?? {});
    headers.set("x-leyra-client", "web");
    const token = tokenStore.get();
    if (token) headers.set("authorization", `Bearer ${token}`);
    let body: BodyInit | undefined;
    if (opts.body !== undefined) {
      if (opts.body instanceof FormData || opts.body instanceof Blob || typeof opts.body === "string") body = opts.body as BodyInit;
      else {
        headers.set("content-type", "application/json");
        body = JSON.stringify(opts.body);
      }
    }
    return doFetch(`${base()}${path}`, { ...opts, headers, body, credentials: "include" });
  };

  const request = async <T>(path: string, opts: RequestOptions = {}): Promise<T> => {
    let res = await send(path, opts);
    if (res.status === 401 && !opts.noRefresh) {
      const refreshed = await refresh();
      if (refreshed && refreshed !== "offline") res = await send(path, opts);
      else if (refreshed === null) config.onUnauthorized?.();
    }
    if (opts.raw) return res as unknown as T;
    const text = await res.text();
    let data: unknown = null;
    if (text) {
      try {
        data = JSON.parse(text);
      } catch {
        data = text;
      }
    }
    if (!res.ok) {
      const err = (data ?? {}) as { error?: string; message?: string; details?: unknown };
      throw new ApiError(res.status, err.error ?? "error", err.message ?? `API error ${res.status}`, err.details);
    }
    return data as T;
  };

  return {
    request,
    refresh,
    get baseUrl() {
      return base();
    },
    get: <T>(path: string, opts?: RequestOptions) => request<T>(path, { ...opts, method: "GET" }),
    post: <T>(path: string, body?: unknown, opts?: RequestOptions) => request<T>(path, { ...opts, method: "POST", body }),
    patch: <T>(path: string, body?: unknown, opts?: RequestOptions) => request<T>(path, { ...opts, method: "PATCH", body }),
    del: <T>(path: string, opts?: RequestOptions) => request<T>(path, { ...opts, method: "DELETE" })
  };
};

export type ApiClient = ReturnType<typeof createApiClient>;

export const api = createApiClient({
  onUnauthorized: () => {
    if (typeof window !== "undefined" && !window.location.pathname.startsWith("/login")) {
      const next = encodeURIComponent(window.location.pathname + window.location.search);
      window.location.assign(`/login?next=${next}`);
    }
  }
});
