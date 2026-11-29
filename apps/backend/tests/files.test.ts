import { it, expect } from "bun:test";
import { eq } from "drizzle-orm";
import { files } from "@leyra/db/src/schema";
import { addMember, call, createWorkspace, describeDb, registerUser } from "./helpers";
import { MemoryStorageDriver, setStorageDriver } from "../src/modules/files/storage";
import { filesService } from "../src/modules/files/service";
import { db } from "../src/db";

describeDb("files", () => {
  const storage = new MemoryStorageDriver();
  setStorageDriver(storage);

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
    storage.objects.add(signed.data.key);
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

    expect((await call("DELETE", `/api/v1/files/${done.data.id}`, { token: owner.token })).status).toBe(200);
    expect(storage.objects.has(signed.data.key)).toBe(false);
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
    storage.objects.add(signed.data.key);
    const removed = await filesService.cleanupOrphans(Date.now() + 25 * 60 * 60 * 1000);
    expect(removed).toBeGreaterThanOrEqual(1);
    expect(storage.objects.has(signed.data.key)).toBe(false);
    expect(await db.select().from(files).where(eq(files.id, signed.data.fileId))).toEqual([]);
  });
});
