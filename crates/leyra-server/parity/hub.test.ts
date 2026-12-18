import { it, expect, beforeAll, afterAll, beforeEach } from "bun:test";
import { call, describeDb, resetLimits, uniqueEmail } from "./helpers";

// parity: the Bun test mutated `config.hub` and signed with hubsso's `sign`; here both go through
// /__test/hub/{config,sign} (auth/hub.rs), and `authLimiter.reset()` is /__test/reset-limits.
const HUB_ASSERTION_HEADER = "X-Pulsar-Hub-Assertion";
const SECRET = "hub-test-secret";
const setHub = (hub: { ssoSecret?: string; workspaceSlug?: string }) => call("POST", "/__test/hub/config", { body: hub });

const assertion = async (email: string, over: Partial<{ aud: string; role: string; name: string; iat: number; exp: number }> = {}, secret = SECRET) => {
  const now = Math.floor(Date.now() / 1000);
  const a = { aud: "leyra", sub: `sub-${email}`, email, name: over.name ?? "Hub Person", role: over.role ?? "member", iat: over.iat ?? now, exp: over.exp ?? now + 120, ...(over.aud ? { aud: over.aud } : {}) };
  return (await call("POST", "/__test/hub/sign", { body: { secret, assertion: a } })).data.value as string;
};

const hubLogin = (value?: string) => call("POST", "/api/v1/auth/hub", { headers: value ? { [HUB_ASSERTION_HEADER]: value } : {} });

describeDb("pulsar hub sign-in", () => {
  const slug = `hub-${crypto.randomUUID().slice(0, 8)}`;

  beforeAll(async () => {
    await setHub({ ssoSecret: SECRET, workspaceSlug: slug });
  });
  afterAll(async () => {
    await call("DELETE", "/__test/hub/config");
  });
  beforeEach(async () => {
    await resetLimits();
  });

  it("is a 404 without the shared secret", async () => {
    await setHub({ ssoSecret: "" });
    try {
      const res = await hubLogin(await assertion(uniqueEmail("nosecret")));
      expect(res.status).toBe(404);
      expect(res.data.error).toBe("not_found");
    } finally {
      await setHub({ ssoSecret: SECRET });
    }
  });

  it("refuses missing, forged, expired and foreign assertions", async () => {
    const email = uniqueEmail("refused");
    expect((await hubLogin()).status).toBe(401);
    expect((await hubLogin(await assertion(email, {}, "wrong-secret"))).status).toBe(401);
    const old = Math.floor(Date.now() / 1000) - 600;
    expect((await hubLogin(await assertion(email, { iat: old, exp: old + 120 }))).status).toBe(401);
    expect((await hubLogin(await assertion(email, { aud: "workdeck" }))).status).toBe(401);
  });

  it("provisions users into the Hub workspace and starts a normal session", async () => {
    const first = uniqueEmail("hubfirst");
    const res = await hubLogin(await assertion(first.toUpperCase() + " ", { name: "First Person" }));
    expect(res.status).toBe(200);
    expect(res.data.user.email).toBe(first);
    expect(res.data.user.name).toBe("First Person");
    expect(res.data.token).toBeString();
    expect(res.data.refresh).toBeString();
    const cookies = res.headers.getSetCookie().join("\n");
    expect(cookies).toContain("leyra_access=");
    expect(cookies).toContain("leyra_refresh=");

    const me = await call("GET", "/api/v1/auth/me", { token: res.data.token });
    expect(me.status).toBe(200);
    expect(me.data.email).toBe(first);

    // The first Hub user created the configured workspace and owns it.
    const list = await call("GET", "/api/v1/workspaces", { token: res.data.token });
    const ws = list.data.find((w: { slug: string }) => w.slug === slug);
    expect(ws).toBeDefined();
    expect(ws.role).toBe("owner");

    // A new user can't sign in with a password (none is set).
    const pw = await call("POST", "/api/v1/auth/login", { body: { email: first, password: "anything-long" } });
    expect(pw.status).toBe(401);

    const second = uniqueEmail("hubsecond");
    const s = await hubLogin(await assertion(second));
    expect(s.status).toBe(200);
    const admin = uniqueEmail("hubadmin");
    const a = await hubLogin(await assertion(admin, { role: "admin" }));
    expect(a.status).toBe(200);

    const members = await call("GET", `/api/v1/workspaces/${ws.id}/members`, { token: res.data.token });
    const roleOf = (email: string) => members.data.find((m: { email: string }) => m.email === email)?.role;
    expect(roleOf(first)).toBe("owner");
    expect(roleOf(second)).toBe("editor");
    expect(roleOf(admin)).toBe("admin");

    // Existing members keep their role on the next Hub sign-in.
    const changed = await call("POST", `/api/v1/workspaces/${ws.id}/members/${s.data.user.id}/role`, { token: res.data.token, body: { role: "viewer" } });
    expect(changed.status).toBe(200);
    expect((await hubLogin(await assertion(second, { role: "admin" }))).status).toBe(200);
    expect((await hubLogin(await assertion(first))).status).toBe(200);
    const after = await call("GET", `/api/v1/workspaces/${ws.id}/members`, { token: res.data.token });
    expect(after.data.find((m: { email: string }) => m.email === second)?.role).toBe("viewer");
    expect(after.data.find((m: { email: string }) => m.email === first)?.role).toBe("owner");
    expect(after.data.filter((m: { email: string }) => m.email === first)).toHaveLength(1);
  });
});
