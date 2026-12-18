import { it, expect, beforeEach } from "bun:test";
import { call, cookieHeader, CSRF_HEADER, describeDb, outbox, registerUser, resetLimits, uniqueEmail } from "./helpers";

describeDb("auth", () => {
  beforeEach(async () => {
    await resetLimits();
  });

  it("registers, logs in and returns the current user", async () => {
    const user = await registerUser("alice");
    const me = await call("GET", "/api/v1/auth/me", { token: user.token });
    expect(me.status).toBe(200);
    expect(me.data.email).toBe(user.email);

    const dup = await call("POST", "/api/v1/auth/register", { body: { email: user.email, password: "another-password" } });
    expect(dup.status).toBe(409);

    const wrong = await call("POST", "/api/v1/auth/login", { body: { email: user.email, password: "nope-nope-nope" } });
    expect(wrong.status).toBe(401);
    const unknown = await call("POST", "/api/v1/auth/login", { body: { email: uniqueEmail(), password: "whatever-pass" } });
    expect(unknown.status).toBe(401);

    const ok = await call("POST", "/api/v1/auth/login", { body: { email: user.email.toUpperCase(), password: user.password } });
    expect(ok.status).toBe(200);
    expect(ok.data.token).toBeString();
    const cookies = ok.headers.getSetCookie().join("\n");
    expect(cookies).toContain("leyra_access=");
    expect(cookies).toContain("leyra_refresh=");
    expect(cookies).toContain("HttpOnly");
  });

  it("rejects weak passwords and bad emails", async () => {
    expect((await call("POST", "/api/v1/auth/register", { body: { email: uniqueEmail(), password: "short" } })).status).toBe(400);
    expect((await call("POST", "/api/v1/auth/register", { body: { email: "not-an-email", password: "long-enough-pass" } })).status).toBe(400);
  });

  it("rotates refresh tokens and revokes the family on reuse", async () => {
    const user = await registerUser("rotate");
    const first = await call("POST", "/api/v1/auth/refresh", { body: { refresh: user.refresh } });
    expect(first.status).toBe(200);
    expect(first.data.refresh).not.toBe(user.refresh);

    // Reusing the old token is detected and kills the whole family, including the new token.
    const reuse = await call("POST", "/api/v1/auth/refresh", { body: { refresh: user.refresh } });
    expect(reuse.status).toBe(401);
    expect(reuse.data.error).toBe("refresh_reused");
    const afterReuse = await call("POST", "/api/v1/auth/refresh", { body: { refresh: first.data.refresh } });
    expect(afterReuse.status).toBe(401);
  });

  it("refreshes from the httpOnly cookie and logs out", async () => {
    const user = await registerUser("cookie");
    const login = await call("POST", "/api/v1/auth/login", { body: { email: user.email, password: user.password } });
    const cookie = cookieHeader(login.headers);
    const refreshed = await call("POST", "/api/v1/auth/refresh", { cookie });
    expect(refreshed.status).toBe(200);
    const logout = await call("POST", "/api/v1/auth/logout", { cookie: cookieHeader(refreshed.headers) });
    expect(logout.status).toBe(200);
    expect(logout.headers.getSetCookie().join("\n")).toContain("Max-Age=0");
    const again = await call("POST", "/api/v1/auth/refresh", { body: { refresh: refreshed.data.refresh } });
    expect(again.status).toBe(401);
  });

  it("requires the CSRF header for cookie-authenticated writes", async () => {
    const user = await registerUser("csrf");
    const cookie = `leyra_access=${user.token}`;
    expect((await call("GET", "/api/v1/workspaces", { cookie })).status).toBe(200);
    expect((await call("POST", "/api/v1/workspaces", { cookie, body: { name: "x" } })).status).toBe(403);
    expect((await call("POST", "/api/v1/workspaces", { cookie, body: { name: "x" }, headers: { [CSRF_HEADER]: "1" } })).status).toBe(201);
  });

  it("signs in with a single-use magic link", async () => {
    const email = uniqueEmail("magic");
    const req = await call("POST", "/api/v1/auth/magic", { body: { email } });
    expect(req.status).toBe(200);
    expect(req.data.status).toBe("sent");
    const mail = (await outbox()).findLast((m) => m.to === email);
    expect(mail?.text).toContain("/login/magic?token=");
    const token = new URL(req.data.devLink).searchParams.get("token")!;
    const verified = await call("POST", "/api/v1/auth/magic/verify", { body: { token } });
    expect(verified.status).toBe(200);
    expect(verified.data.user.email).toBe(email);
    const replay = await call("POST", "/api/v1/auth/magic/verify", { body: { token } });
    expect(replay.status).toBe(401);
  });

  it("updates profile and password", async () => {
    const user = await registerUser("profile");
    const renamed = await call("PATCH", "/api/v1/auth/me", { token: user.token, body: { name: "Renamed" } });
    expect(renamed.data.name).toBe("Renamed");
    const badPw = await call("PATCH", "/api/v1/auth/me", { token: user.token, body: { currentPassword: "wrong-one!", newPassword: "brand-new-password" } });
    expect(badPw.status).toBe(401);
    const goodPw = await call("PATCH", "/api/v1/auth/me", { token: user.token, body: { currentPassword: user.password, newPassword: "brand-new-password" } });
    expect(goodPw.status).toBe(200);
    // Password change revokes outstanding refresh tokens.
    expect((await call("POST", "/api/v1/auth/refresh", { body: { refresh: user.refresh } })).status).toBe(401);
    expect((await call("POST", "/api/v1/auth/login", { body: { email: user.email, password: "brand-new-password" } })).status).toBe(200);
  });

  it("rate limits repeated login attempts", async () => {
    // The Bun test unit-tested RateLimiter; the Rust unit test lives in auth/rate_limit.rs. Here: the HTTP 429.
    const email = uniqueEmail("limited");
    let last = 0;
    for (let i = 0; i < 25; i++) last = (await call("POST", "/api/v1/auth/login", { body: { email, password: "whatever-pass" } })).status;
    expect(last).toBe(429);
    await resetLimits();
  });
});
