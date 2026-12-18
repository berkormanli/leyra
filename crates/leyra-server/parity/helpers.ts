/**
 * Parity suite helpers: the Bun backend's tests (apps/backend/tests), ported to drive a running
 * Rust server over HTTP only. `run.ts` starts the server and sets LEYRA_TEST_BASE_URL.
 * Internals the Bun tests reached into are replaced by test-only endpoints under /__test
 * (the server mounts them with LEYRA_TEST_HOOKS=1).
 */
import { describe } from "bun:test";

export const BASE_URL = process.env.LEYRA_TEST_BASE_URL ?? "http://127.0.0.1:3999";
export const WS_URL = BASE_URL.replace(/^http/, "ws");
export const CSRF_HEADER = "x-leyra-client";
export const hasDb = true;
export const describeDb = describe;

export interface CallOptions {
  token?: string;
  body?: unknown;
  headers?: Record<string, string>;
  cookie?: string;
}

export const call = async (method: string, path: string, opts: CallOptions = {}) => {
  const headers = new Headers(opts.headers ?? {});
  if (opts.token) headers.set("authorization", `Bearer ${opts.token}`);
  if (opts.cookie) headers.set("cookie", opts.cookie);
  let body: BodyInit | undefined;
  if (opts.body !== undefined) {
    if (opts.body instanceof Uint8Array) body = opts.body;
    else {
      headers.set("content-type", "application/json");
      body = typeof opts.body === "string" ? opts.body : JSON.stringify(opts.body);
    }
  }
  const res = await fetch(`${BASE_URL}${path}`, { method, headers, body, redirect: "manual" });
  const text = await res.text();
  let data: any = text;
  try {
    data = text ? JSON.parse(text) : null;
  } catch {
    // non-JSON
  }
  return { status: res.status, data, headers: res.headers };
};

export const uniqueEmail = (prefix = "user") => `${prefix}-${crypto.randomUUID().slice(0, 8)}@test.leyra`;

export interface TestUser {
  id: string;
  email: string;
  token: string;
  refresh: string;
  password: string;
}

export const registerUser = async (prefix = "user"): Promise<TestUser> => {
  const email = uniqueEmail(prefix);
  const password = "correct-horse-battery";
  const res = await call("POST", "/api/v1/auth/register", { body: { email, password, name: prefix } });
  if (res.status !== 201) throw new Error(`register failed: ${res.status} ${JSON.stringify(res.data)}`);
  return { id: res.data.user.id, email, token: res.data.token, refresh: res.data.refresh, password };
};

export const createWorkspace = async (user: TestUser, name = "Test Workspace") => {
  const res = await call("POST", "/api/v1/workspaces", { token: user.token, body: { name } });
  if (res.status !== 201) throw new Error(`workspace failed: ${res.status} ${JSON.stringify(res.data)}`);
  return res.data as { id: string; slug: string; defaultPageId: string };
};

export const addMember = async (owner: TestUser, workspaceId: string, member: TestUser, role: string) => {
  const res = await call("POST", `/api/v1/workspaces/${workspaceId}/members`, { token: owner.token, body: { userId: member.id, role } });
  if (res.status !== 201) throw new Error(`invite failed: ${res.status} ${JSON.stringify(res.data)}`);
  return res.data;
};

export const cookieHeader = (headers: Headers) =>
  headers
    .getSetCookie()
    .map((c) => c.split(";")[0])
    .join("; ");

// ---- test hooks (stand-ins for the Bun suite's direct imports) ----

/** Mails the server "sent" (no SMTP in tests): `outbox` from modules/mail/mailer. */
export const outbox = async (): Promise<Array<{ to: string; subject: string; text: string }>> => (await call("GET", "/__test/outbox")).data;
export const clearOutbox = () => call("DELETE", "/__test/outbox");
/** `authLimiter.reset()` */
export const resetLimits = () => call("POST", "/__test/reset-limits");
export const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
/** Polls `fn` until it returns a truthy value (background work: indexer, automations, plugins). */
export const eventually = async <T>(fn: () => Promise<T>, timeoutMs = 5000): Promise<T> => {
  const started = Date.now();
  let last: T = await fn();
  while (!last && Date.now() - started < timeoutMs) {
    await sleep(50);
    last = await fn();
  }
  return last;
};
