import { describe, it, expect } from "bun:test";
import { call } from "./helpers";

// parity: sign/verify/fromRequest run in the Rust server through /__test/hub/{sign,verify}
// (auth/hub.rs); the same cases are also Rust unit tests in auth/hubsso.rs.
const HUB_ASSERTION_HEADER = "X-Pulsar-Hub-Assertion";

class HubSsoError extends Error {
  constructor(public kind: string) {
    super(kind);
  }
}
const sign = async (secret: string, a: Record<string, unknown>): Promise<string> => {
  const res = await call("POST", "/__test/hub/sign", { body: { secret, assertion: a } });
  if (res.data.error) throw new Error(res.data.error);
  return res.data.value;
};
const verifyResult = async (secret: string, audience: string, value: string | null, at?: Date, headers?: Record<string, string>) => {
  const body: Record<string, unknown> = { secret, audience, ...(at ? { now: at.getTime() } : {}) };
  if (!headers) body.value = value;
  return (await call("POST", "/__test/hub/verify", { body, headers })).data;
};
const verify = async (secret: string, audience: string, value: string | null, at?: Date) => {
  const r = await verifyResult(secret, audience, value, at);
  if (r.kind !== "ok") throw new HubSsoError(r.kind);
  return r.assertion;
};
const fromRequest = async (req: Request, secret: string, audience: string) => {
  const r = await verifyResult(secret, audience, null, undefined, { [HUB_ASSERTION_HEADER]: req.headers.get(HUB_ASSERTION_HEADER) ?? "" });
  if (r.kind !== "ok") throw new HubSsoError(r.kind);
  return r.assertion;
};

// Produced by pulsar-hub-api's Go hubsso.Sign with secret "devsecret".
const GO_VECTOR =
  "eyJpc3MiOiJwdWxzYXItaHViIiwiYXVkIjoibGV5cmEiLCJzdWIiOiJzdWItMSIsImVtYWlsIjoiQmVya0BQdWxzYXIuVGVzdCAiLCJuYW1lIjoiQmVyayDDliIsImdyb3VwcyI6WyJkZXYiLCJodWItYWRtaW5zIl0sInJvbGUiOiJhZG1pbiIsImlhdCI6MTcwMDAwMDAwMCwiZXhwIjoxNzAwMDAwMTIwfQ.787f8881cf2854c347d21ffb7b98d3ccca7d83d80b444be78c8a3090b04371fd";
const GO_VECTOR_NO_GROUPS =
  "eyJpc3MiOiJwdWxzYXItaHViIiwiYXVkIjoibGV5cmEiLCJzdWIiOiJzMiIsImVtYWlsIjoiYUBiLmMiLCJuYW1lIjoiIiwicm9sZSI6Im1lbWJlciIsImlhdCI6MTcwMDAwMDAwMCwiZXhwIjoxNzAwMDAwMDYwfQ.c75cf1562097f3815489dd7efeda9148564e27105a61221da5f9578c93204bf0";
const AT = new Date(1_700_000_030_000);

const kind = async (fn: () => Promise<unknown>) => {
  try {
    await fn();
  } catch (err) {
    return err instanceof HubSsoError ? err.kind : `other: ${String(err)}`;
  }
  return "ok";
};

describe("hubsso", () => {
  it("accepts an assertion signed by the Go implementation", async () => {
    const a = await verify("devsecret", "leyra", GO_VECTOR, AT);
    expect(a).toMatchObject({ iss: "pulsar-hub", aud: "leyra", sub: "sub-1", email: "berk@pulsar.test", name: "Berk Ö", role: "admin", iat: 1700000000, exp: 1700000120 });
    expect(a.groups).toEqual(["dev", "hub-admins"]);
  });

  it("signs byte for byte like Go", async () => {
    expect(
      await sign("devsecret", { aud: "leyra", sub: "sub-1", email: "Berk@Pulsar.Test ", name: "Berk Ö", groups: ["dev", "hub-admins"], role: "admin", iat: 1700000000, exp: 1700000120 })
    ).toBe(GO_VECTOR);
    expect(await sign("devsecret", { aud: "leyra", sub: "s2", email: "a@b.c", name: "", role: "member", iat: 1700000000, exp: 1700000060 })).toBe(GO_VECTOR_NO_GROUPS);
  });

  it("refuses missing, forged, foreign, expired and too long-lived assertions", async () => {
    expect(await kind(() => verify("devsecret", "leyra", "", AT))).toBe("missing");
    expect(await kind(() => verify("devsecret", "leyra", null, AT))).toBe("missing");
    expect(await kind(() => verify("", "leyra", GO_VECTOR, AT))).toBe("invalid");
    expect(await kind(() => verify("other", "leyra", GO_VECTOR, AT))).toBe("invalid");
    expect(await kind(() => verify("devsecret", "leyra", GO_VECTOR.slice(0, -1) + "0", AT))).toBe("invalid");
    expect(await kind(() => verify("devsecret", "leyra", "no-dot", AT))).toBe("invalid");
    expect(await kind(() => verify("devsecret", "workdeck", GO_VECTOR, AT))).toBe("audience");
    expect(await kind(() => verify("devsecret", "leyra", GO_VECTOR, new Date(1_700_000_121_000)))).toBe("expired");
    expect(await kind(() => verify("devsecret", "leyra", GO_VECTOR, new Date(1_699_999_939_000)))).toBe("expired");
    expect(await kind(() => verify("devsecret", "leyra", GO_VECTOR, new Date(1_699_999_940_000)))).toBe("ok");
    const long = await sign("s", { aud: "leyra", sub: "", email: "a@b.c", name: "", role: "member", iat: 1700000000, exp: 1700000121 });
    expect(await kind(() => verify("s", "leyra", long, AT))).toBe("expired");
    const noEmail = await sign("s", { aud: "leyra", sub: "", email: "", name: "", role: "member", iat: 1700000000, exp: 1700000060 });
    expect(await kind(() => verify("s", "leyra", noEmail, AT))).toBe("invalid");
    const payload = Buffer.from(JSON.stringify({ iss: "someone", aud: "leyra", email: "a@b.c", iat: 1700000000, exp: 1700000060 })).toString("base64url");
    const { createHmac } = require("node:crypto") as typeof import("node:crypto");
    const wrongIssuer = `${payload}.${createHmac("sha256", "s").update(payload).digest("hex")}`;
    expect(await kind(() => verify("s", "leyra", wrongIssuer, AT))).toBe("invalid");
  });

  it("reads the header from a request", async () => {
    const now = Math.floor(Date.now() / 1000);
    const value = await sign("k", { aud: "leyra", sub: "x", email: " Mixed@Case.io", name: "M", role: "member", iat: now, exp: now + 120 });
    const req = new Request("http://x/api/v1/auth/hub", { method: "POST", headers: { [HUB_ASSERTION_HEADER]: value } });
    expect((await fromRequest(req, "k", "leyra")).email).toBe("mixed@case.io");
    expect((await sign("k", { aud: "leyra", sub: "", email: "<&>", name: "", role: "", iat: 1, exp: 2 })).split(".")[0]).toBe(
      Buffer.from('{"iss":"pulsar-hub","aud":"leyra","sub":"","email":"\\u003c\\u0026\\u003e","name":"","role":"","iat":1,"exp":2}').toString("base64url")
    );
  });
});
