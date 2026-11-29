import { parseCookies, unauthorized, HttpError } from "../../http";
import { verifyAccessToken } from "./tokens";

export const ACCESS_COOKIE = "leyra_access";
export const REFRESH_COOKIE = "leyra_refresh";
export const CSRF_HEADER = "x-leyra-client";

export interface AuthContext {
  userId: string;
  email: string;
  name: string | null;
  via: "bearer" | "cookie" | "query";
}

const SAFE_METHODS = new Set(["GET", "HEAD", "OPTIONS"]);

export const readAccessToken = (request: Request): { token: string; via: AuthContext["via"] } | null => {
  const header = request.headers.get("authorization");
  if (header?.startsWith("Bearer ")) return { token: header.slice(7).trim(), via: "bearer" };
  const cookie = parseCookies(request.headers.get("cookie"))[ACCESS_COOKIE];
  if (cookie) return { token: cookie, via: "cookie" };
  return null;
};

export const authenticateToken = async (token: string, via: AuthContext["via"]): Promise<AuthContext> => {
  try {
    const claims = await verifyAccessToken(token);
    return { userId: claims.sub, email: claims.email, name: claims.name ?? null, via };
  } catch {
    throw unauthorized("invalid or expired token");
  }
};

/**
 * Resolves the caller from `Authorization: Bearer` or the httpOnly access cookie.
 * Cookie-authenticated state-changing requests must carry the `x-leyra-client` header
 * (forces a CORS preflight, which only allowed origins pass) as CSRF protection.
 */
export const requireAuth = async (request: Request): Promise<AuthContext> => {
  const found = readAccessToken(request);
  if (!found) throw unauthorized();
  const ctx = await authenticateToken(found.token, found.via);
  if (found.via === "cookie" && !SAFE_METHODS.has(request.method) && !request.headers.get(CSRF_HEADER)) {
    throw new HttpError(403, "csrf", `missing ${CSRF_HEADER} header`);
  }
  return ctx;
};
