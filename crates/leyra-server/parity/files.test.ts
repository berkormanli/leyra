import { it, expect } from "bun:test";
import { addMember, call, createWorkspace, describeDb, registerUser } from "./helpers";

// parity: the Bun test swapped in a MemoryStorageDriver and called filesService/db directly. The
// Rust memory (and disk) driver serves objects through signed /api/v1/files/blob URLs, so
// `storage.objects.add(key)` is a real PUT to the signed URL, and the rest goes through
// /__test/files/* hooks (routes/files.rs).
const storage = {
  /** `storage.objects.add(key)`: uploads to the signed URL. */
  put: async (signed: { url: string; headers: Record<string, string> }, body = "hello") => {
    const res = await fetch(signed.url, { method: "PUT", headers: signed.headers, body });
    expect(res.status).toBe(200);
  },
  has: async (key: string) => (await call("GET", `/__test/files/object?key=${encodeURIComponent(key)}`)).data.exists as boolean
};
const filesService = {
  cleanupOrphans: async (now: number) => (await call("POST", "/__test/files/cleanup", { body: { now } })).data.removed as number
};
const fileRows = async (id: string) => (await call("GET", `/__test/files/record/${id}`)).data;

describeDb("files", () => {
  it("signs, finalizes, lists, downloads and deletes", async () => {
    const owner = await registerUser("uploader");
    const ws = await createWorkspace(owner);
    const signed = await call("POST", "/api/v1/files/sign", { token: owner.token, body: { workspaceId: ws.id, filename: "../../etc/report final.pdf", mime: "application/pdf", size: 1234 } });
    expect(signed.status).toBe(200);
    expect(signed.data.method).toBe("PUT");
    expect(signed.data.headers["content-type"]).toBe("application/pdf");
    expect(signed.data.key).toStartWith(`${ws.id}/`);
    expect(signed.data.key).toEndWith("/report final.pdf");

    const early = await call("POST", "/api/v1/files/metadata", { token: owner.token, body: { workspaceId: ws.id, key: signed.data.key } });
    expect(early.status).toBe(409);
    await storage.put(signed.data, "%PDF-1.4 test");
    const done = await call("POST", "/api/v1/files/metadata", { token: owner.token, body: { workspaceId: ws.id, key: signed.data.key } });
    expect(done.status).toBe(200);
    expect(done.data.status).toBe("ready");

    const list = await call("GET", `/api/v1/files?workspaceId=${ws.id}`, { token: owner.token });
    expect(list.data.map((f: any) => f.id)).toEqual([done.data.id]);
    const download = await call("GET", `/api/v1/files/${done.data.id}/download`, { token: owner.token });
    expect(download.data.url).toContain("method=GET");
    const content = await call("GET", `/api/v1/files/${done.data.id}/content`, { cookie: `leyra_access=${owner.token}` });
    expect(content.status).toBe(302);
    const legacy = await call("POST", "/api/v1/files/sign-download", { token: owner.token, body: { workspaceId: ws.id, key: signed.data.key } });
    expect(legacy.status).toBe(200);

    // parity: the signed URLs work without a session (Rust serves them itself).
    const object = await fetch(content.headers.get("location")!);
    expect(object.status).toBe(200);
    expect(object.headers.get("content-type")).toBe("application/pdf");
    expect(await object.text()).toBe("%PDF-1.4 test");
    expect((await fetch(download.data.url.replace("method=GET", "method=PUT"), { method: "PUT", body: "x" })).status).toBe(403);

    expect((await call("DELETE", `/api/v1/files/${done.data.id}`, { token: owner.token })).status).toBe(200);
    expect(await storage.has(signed.data.key)).toBe(false);
  });

  it("enforces size limits, safe mime types and permissions", async () => {
    const owner = await registerUser("limits");
    const viewer = await registerUser("fviewer");
    const outsider = await registerUser("foutsider");
    const ws = await createWorkspace(owner);
    await addMember(owner, ws.id, viewer, "viewer");
    const huge = await call("POST", "/api/v1/files/sign", { token: owner.token, body: { workspaceId: ws.id, filename: "big.bin", mime: "application/octet-stream", size: 10 ** 10 } });
    expect(huge.status).toBe(413);
    const html = await call("POST", "/api/v1/files/sign", { token: owner.token, body: { workspaceId: ws.id, filename: "x.html", mime: "text/html", size: 10 } });
    expect(html.data.headers["content-type"]).toBe("application/octet-stream");
    expect((await call("POST", "/api/v1/files/sign", { token: viewer.token, body: { workspaceId: ws.id, filename: "a.txt", mime: "text/plain", size: 1 } })).status).toBe(403);
    expect((await call("GET", `/api/v1/files?workspaceId=${ws.id}`, { token: outsider.token })).status).toBe(404);
  });

  it("cleans up uploads that were never finalized", async () => {
    const owner = await registerUser("cleanup");
    const ws = await createWorkspace(owner);
    const signed = await call("POST", "/api/v1/files/sign", { token: owner.token, body: { workspaceId: ws.id, filename: "a.txt", mime: "text/plain", size: 5 } });
    await storage.put(signed.data);
    const removed = await filesService.cleanupOrphans(Date.now() + 25 * 60 * 60 * 1000);
    expect(removed).toBeGreaterThanOrEqual(1);
    expect(await storage.has(signed.data.key)).toBe(false);
    expect(await fileRows(signed.data.fileId)).toEqual([]);
  });
});
