import { describe, it, expect, beforeAll, afterAll } from "bun:test";
import { mkdtemp, mkdir, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { BASE_URL, call } from "./helpers";

// parity: `createWebHandler(dir)` is the running server with its web dir pointed at `dir` through
// /__test/web/dir (web.rs). "The handler returned null" (not a web request) becomes "the API
// answered": the response is not the SPA (it is the API's JSON / the route's own answer).
// Every web.rs response (files, index.html, its own 400/404 text) carries nosniff; API JSON doesn't.
const isWebResponse = (res: Response) => res.headers.get("x-content-type-options") === "nosniff" && !(res.headers.get("content-type") ?? "").includes("json");

describe("static web app (LEYRA_WEB_DIR)", () => {
  let dir: string;
  let outside: string;

  beforeAll(async () => {
    const base = await mkdtemp(join(tmpdir(), "leyra-web-"));
    dir = join(base, "dist");
    outside = join(base, "secret.txt");
    await mkdir(join(dir, "assets"), { recursive: true });
    await writeFile(join(dir, "index.html"), "<!doctype html><title>Leyra</title>");
    await writeFile(join(dir, "assets", "x.js"), "console.log(1)");
    await writeFile(outside, "do not serve");
    expect((await call("POST", "/__test/web/dir", { body: { dir } })).status).toBe(200);
  });
  afterAll(async () => {
    await call("POST", "/__test/web/dir", { body: { dir: "" } });
    await rm(join(dir, ".."), { recursive: true, force: true });
  });

  const get = (path: string, method = "GET") => fetch(`${BASE_URL}${path}`, { method, redirect: "manual" });
  /** `createWebHandler(dir)(request)`: null when the web handler doesn't serve the request. */
  const web = async (path: string, method = "GET") => {
    const res = await get(path, method);
    return isWebResponse(res) ? res : null;
  };

  it("serves files, with long caching for hashed assets", async () => {
    const res = (await get("/assets/x.js"))!;
    expect(res.status).toBe(200);
    expect(await res.text()).toBe("console.log(1)");
    expect(res.headers.get("cache-control")).toContain("immutable");
    expect(res.headers.get("content-type")).toContain("javascript");
    const head = (await get("/assets/x.js", "HEAD"))!;
    expect(head.status).toBe(200);
    expect(head.headers.get("content-length")).toBe("14");
  });

  it("falls back to index.html for client routes", async () => {
    for (const path of ["/", "/w/123/p/456", "/login?next=%2F"]) {
      const res = (await get(path))!;
      expect(res.status).toBe(200);
      expect(await res.text()).toContain("<title>Leyra</title>");
      expect(res.headers.get("cache-control")).toBe("no-cache");
    }
    expect((await get("/assets/missing.js"))!.status).toBe(404);
  });

  it("refuses traversal and leaves the API, health and sync alone", async () => {
    expect((await get("/..%2fsecret.txt"))!.status).toBe(404);
    // URL parsing already resolves dot segments: this is "/secret.txt" inside the dir (SPA fallback).
    expect(await (await get("/%2e%2e/secret.txt"))!.text()).not.toContain("do not serve");
    expect((await get("/assets/..%2f..%2fsecret.txt"))!.status).toBe(404);
    expect(await web("/api/v1/workspaces")).toBeNull();
    expect(await web("/health")).toBeNull();
    expect(await web("/sync?docId=x")).toBeNull();
    expect(await web("/", "POST")).toBeNull();
    // parity: `isWebPath("/apiary")` (pure; also a Rust unit test): /apiary gets the SPA.
    expect(await (await get("/apiary")).text()).toContain("<title>Leyra</title>");
  });

  it("is wired into the API handler", async () => {
    const page = await get("/w/abc");
    expect(page.status).toBe(200);
    expect(await page.text()).toContain("Leyra");
    const api = await get("/api/v1/nope");
    expect(api.status).toBe(404);
    expect((await api.json()).error).toBe("not_found");
  });
});
