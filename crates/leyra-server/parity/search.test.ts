import { describe, it, expect } from "bun:test";
import { addMember, call, createWorkspace, describeDb, registerUser } from "./helpers";

// parity: `buildAccessFilter` and `indexer.flush()` are reached through /__test/search/* hooks
// (routes/search.rs); the index is SQLite FTS5 instead of the MemorySearchClient, and the server
// registers the search hooks itself at startup.
const buildAccessFilter = async (opts: { workspaceIds: string[]; grantedIds?: string[]; grantedField?: "id" | "dbId" }) =>
  (await call("POST", "/__test/search/access-filter", { body: opts })).data.filter as string | null;
const indexer = { flush: () => call("POST", "/__test/search/flush") };

describe("search filters", () => {
  it("only interpolates uuids", async () => {
    const a = "11111111-1111-4111-8111-111111111111";
    expect(await buildAccessFilter({ workspaceIds: [a, '" OR 1=1 --'] })).toBe(`workspaceId IN ["${a}"]`);
    expect(await buildAccessFilter({ workspaceIds: [], grantedIds: [a], grantedField: "dbId" })).toBe(`dbId IN ["${a}"]`);
    expect(await buildAccessFilter({ workspaceIds: [] })).toBeNull();
  });
});

describeDb("search", () => {
  it("indexes pages and entries and filters by membership", async () => {
    const alice = await registerUser("salice");
    const bob = await registerUser("sbob");
    const wsA = await createWorkspace(alice, "Alpha");
    const wsB = await createWorkspace(bob, "Beta");
    const page = (await call("POST", "/api/v1/pages", { token: alice.token, body: { workspaceId: wsA.id, title: "Quarterly zebra plan", markdown: "unicorn budget" } })).data;
    await call("POST", "/api/v1/pages", { token: bob.token, body: { workspaceId: wsB.id, title: "Bob zebra notes" } });
    const database = (await call("POST", "/api/v1/databases", { token: alice.token, body: { workspaceId: wsA.id, name: "Zoo" } })).data;
    await call("POST", `/api/v1/databases/${database.id}/entries`, { token: alice.token, body: { title: "zebra entry" } });
    await indexer.flush();

    const res = await call("GET", "/api/v1/search?q=zebra", { token: alice.token });
    expect(res.status).toBe(200);
    expect(res.data.hits.map((h: any) => h.kind).sort()).toEqual(["entry", "page"]);
    expect(res.data.hits.every((h: any) => h.workspaceId === wsA.id)).toBe(true);
    const body = await call("GET", "/api/v1/search?q=unicorn", { token: alice.token });
    expect(body.data.hits.map((h: any) => h.id)).toEqual([page.id]);

    expect((await call("GET", `/api/v1/search?q=zebra&workspaceId=${wsB.id}`, { token: alice.token })).status).toBe(403);

    await addMember(bob, wsB.id, alice, "viewer");
    const both = await call("GET", "/api/v1/search?q=zebra", { token: alice.token });
    expect(both.data.hits.length).toBe(3);

    await call("DELETE", `/api/v1/pages/${page.id}`, { token: alice.token });
    await indexer.flush();
    const afterDelete = await call("GET", "/api/v1/search?q=unicorn", { token: alice.token });
    expect(afterDelete.data.hits).toEqual([]);
  });
});
