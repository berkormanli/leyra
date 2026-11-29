import { isUuid } from "@leyra/shared";

/** Error carrying an HTTP status; mapped to `{ error, message }` JSON by the app error handler. */
export class HttpError extends Error {
  constructor(
    public status: number,
    public code: string,
    message?: string,
    public details?: unknown
  ) {
    super(message ?? code);
  }
}

export const badRequest = (message: string, details?: unknown) => new HttpError(400, "bad_request", message, details);
export const unauthorized = (message = "authentication required") => new HttpError(401, "unauthorized", message);
export const forbidden = (message = "insufficient permissions") => new HttpError(403, "forbidden", message);
export const notFound = (what = "resource") => new HttpError(404, "not_found", `${what} not found`);
export const conflict = (message: string, details?: unknown) => new HttpError(409, "conflict", message, details);

export const json = (data: unknown, status = 200, headers: HeadersInit = {}) => {
  const h = new Headers(headers);
  h.set("content-type", "application/json; charset=utf-8");
  return new Response(JSON.stringify(data), { status, headers: h });
};

export const errorResponse = (err: HttpError) =>
  json({ error: err.code, message: err.message, ...(err.details !== undefined ? { details: err.details } : {}) }, err.status);

export type Body = Record<string, unknown>;

export const asBody = (body: unknown): Body => (body && typeof body === "object" && !Array.isArray(body) ? (body as Body) : {});

export const requireString = (body: Body, key: string, opts: { max?: number; min?: number } = {}): string => {
  const value = body[key];
  if (typeof value !== "string" || value.trim().length < (opts.min ?? 1)) throw badRequest(`${key} required`);
  if (opts.max && value.length > opts.max) throw badRequest(`${key} too long (max ${opts.max})`);
  return value.trim();
};

export const optionalString = (body: Body, key: string, max = 2000): string | undefined => {
  const value = body[key];
  if (value === undefined || value === null) return undefined;
  if (typeof value !== "string") throw badRequest(`${key} must be a string`);
  if (value.length > max) throw badRequest(`${key} too long (max ${max})`);
  return value;
};

export const requireUuid = (value: unknown, name: string): string => {
  if (!isUuid(value)) throw badRequest(`${name} must be a uuid`);
  return value;
};

export const optionalUuid = (value: unknown, name: string): string | undefined => {
  if (value === undefined || value === null || value === "") return undefined;
  return requireUuid(value, name);
};

export const optionalInt = (value: unknown, name: string, { min = 0, max = Number.MAX_SAFE_INTEGER } = {}) => {
  if (value === undefined || value === null || value === "") return undefined;
  const n = Number(value);
  if (!Number.isInteger(n) || n < min || n > max) throw badRequest(`${name} must be an integer between ${min} and ${max}`);
  return n;
};

export const clientIp = (request: Request) =>
  request.headers.get("x-forwarded-for")?.split(",")[0]?.trim() || request.headers.get("x-real-ip") || undefined;

export const parseCookies = (header: string | null): Record<string, string> => {
  const out: Record<string, string> = {};
  if (!header) return out;
  for (const part of header.split(";")) {
    const idx = part.indexOf("=");
    if (idx === -1) continue;
    const key = part.slice(0, idx).trim();
    if (!key) continue;
    try {
      out[key] = decodeURIComponent(part.slice(idx + 1).trim());
    } catch {
      out[key] = part.slice(idx + 1).trim();
    }
  }
  return out;
};

export interface CookieOptions {
  maxAge?: number;
  path?: string;
  httpOnly?: boolean;
  secure?: boolean;
  sameSite?: "Lax" | "Strict" | "None";
}

export const serializeCookie = (name: string, value: string, opts: CookieOptions = {}) => {
  const parts = [`${name}=${encodeURIComponent(value)}`, `Path=${opts.path ?? "/"}`, `SameSite=${opts.sameSite ?? "Lax"}`];
  if (opts.maxAge !== undefined) parts.push(`Max-Age=${Math.floor(opts.maxAge)}`);
  if (opts.httpOnly !== false) parts.push("HttpOnly");
  if (opts.secure) parts.push("Secure");
  return parts.join("; ");
};

export const slugify = (input: string) =>
  input
    .toLowerCase()
    .normalize("NFKD")
    .replace(/[̀-ͯ]/g, "")
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 48) || "workspace";
