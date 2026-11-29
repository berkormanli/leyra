import { describe, it, expect } from "bun:test";
import { createApiClient, ApiError } from "../src/lib/api/client";
import { tokenStore } from "../src/lib/stores/auth";

const json = (data: unknown, status = 200) => new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });

describe("api client", () => {
  it("sends bearer + CSRF headers and refreshes once on 401", async () => {
    tokenStore.set("old");
    const calls: Array<{ url: string; auth: string | null; csrf: string | null }> = [];
    const fetchMock = (async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      const headers = new Headers(init?.headers);
      calls.push({ url, auth: headers.get("authorization"), csrf: headers.get("x-leyra-client") });
      if (url.endsWith("/auth/refresh")) return json({ token: "new", expiresIn: 900, user: { id: "u", email: "e", name: null } });
      if (headers.get("authorization") === "Bearer old") return json({ error: "unauthorized" }, 401);
      return json({ ok: true });
    }) as typeof fetch;
    const client = createApiClient({ baseUrl: "http://api", fetch: fetchMock });
    expect(await client.get<{ ok: boolean }>("/api/v1/workspaces")).toEqual({ ok: true });
    expect(calls.map((c) => c.url)).toEqual(["http://api/api/v1/workspaces", "http://api/api/v1/auth/refresh", "http://api/api/v1/workspaces"]);
    expect(calls[2].auth).toBe("Bearer new");
    expect(calls.every((c) => c.csrf === "web")).toBe(true);
    expect(tokenStore.get()).toBe("new");
  });

  it("surfaces API errors with status and code", async () => {
    tokenStore.set("t");
    const client = createApiClient({ baseUrl: "http://api", fetch: (async () => json({ error: "conflict", message: "taken", details: ["x"] }, 409)) as unknown as typeof fetch });
    const err = await client.post("/x", {}).catch((e) => e);
    expect(err).toBeInstanceOf(ApiError);
    expect(err).toMatchObject({ status: 409, code: "conflict", message: "taken", details: ["x"] });
  });

  it("distinguishes offline from an invalid session on refresh", async () => {
    let unauthorized = 0;
    const offline = createApiClient({
      baseUrl: "http://api",
      fetch: (async () => {
        throw new TypeError("network down");
      }) as unknown as typeof fetch,
      onUnauthorized: () => unauthorized++
    });
    expect(await offline.refresh()).toBe("offline");
    const expired = createApiClient({ baseUrl: "http://api", fetch: (async () => json({ error: "unauthorized" }, 401)) as unknown as typeof fetch, onUnauthorized: () => unauthorized++ });
    tokenStore.set("x");
    await expect(expired.get("/y")).rejects.toBeInstanceOf(ApiError);
    expect(unauthorized).toBe(1);
  });
});
