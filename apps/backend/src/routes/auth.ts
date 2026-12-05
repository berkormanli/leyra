import { config } from "../config";
import { asBody, clientIp, HttpError, json, optionalString, parseCookies, requireString, serializeCookie } from "../http";
import { authService, type IssuedTokens } from "../modules/auth/service";
import { ACCESS_COOKIE, REFRESH_COOKIE } from "../modules/auth/middleware";
import { RateLimiter } from "../modules/auth/rate-limit";
import { audit } from "../modules/audit/service";
import { fromRequest, HubSsoError } from "../modules/auth/hubsso";
import { provisionHubUser } from "../modules/auth/hub";
import { authed, type App, type RouteCtx } from "./context";

export const authLimiter = new RateLimiter(config.auth.rateLimitPerMinute);
const REFRESH_PATH = "/api/v1/auth";

const cookieBase = { httpOnly: true, secure: config.auth.secureCookies, sameSite: "Lax" as const };

const withSession = (tokens: IssuedTokens, status = 200) => {
  const res = json(tokens, status);
  res.headers.append("set-cookie", serializeCookie(ACCESS_COOKIE, tokens.token, { ...cookieBase, path: "/", maxAge: config.auth.accessTtlSeconds }));
  res.headers.append("set-cookie", serializeCookie(REFRESH_COOKIE, tokens.refresh, { ...cookieBase, path: REFRESH_PATH, maxAge: config.auth.refreshTtlSeconds }));
  return res;
};

const clearSession = (body: unknown = { status: "signed_out" }) => {
  const res = json(body);
  res.headers.append("set-cookie", serializeCookie(ACCESS_COOKIE, "", { ...cookieBase, path: "/", maxAge: 0 }));
  res.headers.append("set-cookie", serializeCookie(REFRESH_COOKIE, "", { ...cookieBase, path: REFRESH_PATH, maxAge: 0 }));
  return res;
};

const limit = (request: Request, scope: string, key = "") => {
  if (!authLimiter.take(`${scope}:${clientIp(request) ?? "local"}:${key}`)) {
    throw new HttpError(429, "rate_limited", "too many attempts, try again in a minute");
  }
};

const readRefresh = (request: Request, body: Record<string, unknown>) =>
  (typeof body.refresh === "string" && body.refresh) || parseCookies(request.headers.get("cookie"))[REFRESH_COOKIE] || undefined;

export const registerAuthRoutes = (app: App) => {
  app.post("/api/v1/auth/register", async ({ body, request }: RouteCtx) => {
    const b = asBody(body);
    const email = requireString(b, "email", { max: 254 });
    limit(request, "register", email.toLowerCase());
    const tokens = await authService.register(
      { email, password: String(b.password ?? ""), name: optionalString(b, "name", 120) },
      request.headers.get("user-agent") ?? undefined
    );
    await audit.record({ actorId: tokens.user.id, action: "auth.register", resourceType: "user", resourceId: tokens.user.id, ip: clientIp(request) });
    return withSession(tokens, 201);
  });

  app.post("/api/v1/auth/login", async ({ body, request }: RouteCtx) => {
    const b = asBody(body);
    const email = requireString(b, "email", { max: 254 });
    limit(request, "login", email.toLowerCase());
    const tokens = await authService.login({ email, password: String(b.password ?? "") }, request.headers.get("user-agent") ?? undefined);
    await audit.record({ actorId: tokens.user.id, action: "auth.login", resourceType: "user", resourceId: tokens.user.id, ip: clientIp(request) });
    return withSession(tokens);
  });

  /**
   * Pulsar Hub sign-in: the Hub's gateway adds a signed X-Pulsar-Hub-Assertion; with
   * LEYRA_HUB_SSO_SECRET set, a valid assertion for "leyra" finds or creates the user (and their
   * workspace membership, see provisionHubUser) and starts the same session as /login does.
   * Without the secret the route doesn't exist (404), so a standalone Leyra behaves as before.
   */
  app.post("/api/v1/auth/hub", async ({ request }: RouteCtx) => {
    if (!config.hub.ssoSecret) throw new HttpError(404, "not_found", "route not found");
    let assertion;
    try {
      assertion = fromRequest(request, config.hub.ssoSecret, "leyra");
    } catch (err) {
      if (err instanceof HubSsoError) {
        throw new HttpError(401, "unauthorized", err.kind === "missing" ? "sign in to the Pulsar Hub first" : "the Pulsar Hub sign-in could not be verified");
      }
      throw err;
    }
    limit(request, "hub", assertion.email);
    const provisioned = await provisionHubUser(assertion);
    const tokens = await authService.startSession(provisioned.user, request.headers.get("user-agent") ?? undefined);
    await audit.record({
      workspaceId: provisioned.workspaceId,
      actorId: provisioned.user.id,
      action: "auth.hub_login",
      resourceType: "user",
      resourceId: provisioned.user.id,
      metadata: { role: provisioned.role, createdWorkspace: provisioned.createdWorkspace },
      ip: clientIp(request)
    });
    return withSession(tokens);
  });

  app.post("/api/v1/auth/magic", async ({ body, request }: RouteCtx) => {
    const email = requireString(asBody(body), "email", { max: 254 });
    limit(request, "magic", email.toLowerCase());
    return authService.requestMagicLink(email);
  });

  app.post("/api/v1/auth/magic/verify", async ({ body, request }: RouteCtx) => {
    const token = requireString(asBody(body), "token", { max: 200 });
    limit(request, "magic-verify");
    const tokens = await authService.verifyMagicLink(token, request.headers.get("user-agent") ?? undefined);
    await audit.record({ actorId: tokens.user.id, action: "auth.magic_login", resourceType: "user", resourceId: tokens.user.id, ip: clientIp(request) });
    return withSession(tokens);
  });

  app.post("/api/v1/auth/refresh", async ({ body, request }: RouteCtx) => {
    const refresh = readRefresh(request, asBody(body));
    if (!refresh) throw new HttpError(401, "unauthorized", "no session");
    try {
      return withSession(await authService.refresh(refresh, request.headers.get("user-agent") ?? undefined));
    } catch (err) {
      if (err instanceof HttpError && err.status === 401) {
        const res = clearSession({ error: err.code, message: err.message });
        return new Response(res.body, { status: 401, headers: res.headers });
      }
      throw err;
    }
  });

  app.post("/api/v1/auth/logout", async ({ body, request }: RouteCtx) => {
    await authService.logout(readRefresh(request, asBody(body)));
    return clearSession();
  });

  app.get(
    "/api/v1/auth/me",
    authed(async ({ auth }) => {
      const user = await authService.getUser(auth.userId);
      if (!user) throw new HttpError(401, "unauthorized", "user no longer exists");
      return user;
    })
  );

  app.patch(
    "/api/v1/auth/me",
    authed(async ({ auth, body }) =>
      authService.updateProfile(auth.userId, {
        name: optionalString(body, "name", 120),
        currentPassword: optionalString(body, "currentPassword", 512),
        newPassword: optionalString(body, "newPassword", 512)
      })
    )
  );

  return app;
};
