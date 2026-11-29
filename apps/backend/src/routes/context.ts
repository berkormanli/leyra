import type { Elysia } from "elysia";
import { requireAuth, type AuthContext } from "../modules/auth/middleware";
import { asBody, clientIp, type Body } from "../http";

export type App = Elysia;

export interface RouteCtx {
  request: Request;
  params: Record<string, string>;
  query: Record<string, string | undefined>;
  body: unknown;
}

export interface AuthedCtx {
  request: Request;
  params: Record<string, string>;
  query: Record<string, string | undefined>;
  body: Body;
  auth: AuthContext;
  ip?: string;
}

/** Wraps a handler with authentication and normalised body/query access. */
export const authed =
  <T>(handler: (ctx: AuthedCtx) => Promise<T> | T) =>
  async (ctx: RouteCtx) => {
    const auth = await requireAuth(ctx.request);
    return handler({
      request: ctx.request,
      params: ctx.params ?? {},
      query: (ctx.query ?? {}) as Record<string, string | undefined>,
      body: asBody(ctx.body),
      auth,
      ip: clientIp(ctx.request)
    });
  };
