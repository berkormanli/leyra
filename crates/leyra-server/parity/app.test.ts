import { describe, it, expect } from "bun:test";
import { BASE_URL, call, describeDb } from "./helpers";

describe("app bootstrap", () => {
  const handler = (req: Request) => fetch(new Request(BASE_URL + new URL(req.url).pathname, req));

  it("answers CORS preflight only for allowed origins", async () => {
    const allowed = await handler(new Request("http://localhost/api/v1/pages", { method: "OPTIONS", headers: { origin: "http://localhost:5173" } }));
    expect(allowed.status).toBe(204);
    expect(allowed.headers.get("access-control-allow-origin")).toBe("http://localhost:5173");
    expect(allowed.headers.get("access-control-allow-credentials")).toBe("true");
    const denied = await handler(new Request("http://localhost/api/v1/pages", { method: "OPTIONS", headers: { origin: "https://evil.example" } }));
    expect(denied.headers.get("access-control-allow-origin")).toBeNull();
  });

  it("returns JSON errors for unknown routes and missing auth", async () => {
    const missing = await call("GET", "/api/v1/nope");
    expect(missing.status).toBe(404);
    expect(missing.data.error).toBe("not_found");
    const unauth = await call("GET", "/api/v1/workspaces");
    expect(unauth.status).toBe(401);
    const badToken = await call("GET", "/api/v1/workspaces", { token: "garbage" });
    expect(badToken.status).toBe(401);
  });
});

describeDb("health", () => {
  it("reports dependency status", async () => {
    const res = await call("GET", "/health");
    expect(res.status).toBe(200);
    expect(res.data.checks.db).toBe(true);
  });
});
