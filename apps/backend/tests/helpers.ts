import { createApiHandler, createApp } from "../src/app";
import { CSRF_HEADER } from "../src/modules/auth/middleware";

export const hasDb = Boolean(process.env.TEST_DATABASE_URL);
/** Integration suites need Postgres: `bun run test:db` (or set TEST_DATABASE_URL). */
export const describeDb = hasDb ? (await import("bun:test")).describe : (await import("bun:test")).describe.skip;

const handler = createApiHandler(createApp());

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
    headers.set("content-type", "application/json");
    body = typeof opts.body === "string" ? opts.body : JSON.stringify(opts.body);
  }
  const res = await handler(new Request(`http://localhost${path}`, { method, headers, body }));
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

export { CSRF_HEADER };
