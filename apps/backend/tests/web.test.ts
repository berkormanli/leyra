import { describe, it, expect, beforeAll, afterAll } from "bun:test";
import { mkdtemp, mkdir, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createWebHandler, isWebPath } from "../src/web";
import { createApiHandler, createApp } from "../src/app";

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
  });
  afterAll(async () => {
    await rm(join(dir, ".."), { recursive: true, force: true });
  });

  const get = (path: string, method = "GET") => createWebHandler(dir)(new Request(`http://localhost${path}`, { method }));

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
    expect(await get("/api/v1/workspaces")).toBeNull();
    expect(await get("/health")).toBeNull();
    expect(await get("/sync?docId=x")).toBeNull();
    expect(await get("/", "POST")).toBeNull();
    expect(isWebPath("/apiary")).toBe(true);
  });

  it("is wired into the API handler", async () => {
    const handler = createApiHandler(createApp(), { webDir: dir });
    const page = await handler(new Request("http://localhost/w/abc"));
    expect(page.status).toBe(200);
    expect(await page.text()).toContain("Leyra");
    const api = await handler(new Request("http://localhost/api/v1/nope"));
    expect(api.status).toBe(404);
    expect((await api.json()).error).toBe("not_found");
  });
});
