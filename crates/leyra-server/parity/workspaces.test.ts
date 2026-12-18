import { it, expect } from "bun:test";
import { addMember, call, createWorkspace, describeDb, registerUser } from "./helpers";

describeDb("workspaces & memberships", () => {
  it("provisions a workspace with owner membership and a default page", async () => {
    const owner = await registerUser("owner");
    const ws = await createWorkspace(owner, "Acme Inc");
    expect(ws.slug).toStartWith("acme-inc");
    const list = await call("GET", "/api/v1/workspaces", { token: owner.token });
    expect(list.data.find((w: any) => w.id === ws.id)?.role).toBe("owner");
    const tree = await call("GET", `/api/v1/workspaces/${ws.id}/tree`, { token: owner.token });
    expect(tree.data.pages.map((p: any) => p.id)).toContain(ws.defaultPageId);
    const blocks = await call("GET", `/api/v1/pages/${ws.defaultPageId}/blocks`, { token: owner.token });
    expect(blocks.data[0].props.text).toContain("Acme Inc");
  });

  it("rejects taken slugs instead of joining someone else's workspace", async () => {
    const a = await registerUser("slug-a");
    const b = await registerUser("slug-b");
    const slug = `team-${crypto.randomUUID().slice(0, 6)}`;
    expect((await call("POST", "/api/v1/workspaces", { token: a.token, body: { name: "Team", slug } })).status).toBe(201);
    const stolen = await call("POST", "/api/v1/workspaces", { token: b.token, body: { name: "Team", slug } });
    expect(stolen.status).toBe(409);
    const wsList = await call("GET", "/api/v1/workspaces", { token: b.token });
    expect(wsList.data.some((w: any) => w.slug === slug)).toBe(false);
  });

  it("enforces roles across members", async () => {
    const owner = await registerUser("owner2");
    const viewer = await registerUser("viewer");
    const admin = await registerUser("admin");
    const outsider = await registerUser("outsider");
    const ws = await createWorkspace(owner);
    await addMember(owner, ws.id, viewer, "viewer");
    await addMember(owner, ws.id, admin, "admin");

    // non-members can't even see the workspace
    expect((await call("GET", `/api/v1/workspaces/${ws.id}`, { token: outsider.token })).status).toBe(404);
    // viewers read but cannot write
    expect((await call("GET", `/api/v1/workspaces/${ws.id}/tree`, { token: viewer.token })).status).toBe(200);
    expect((await call("POST", "/api/v1/pages", { token: viewer.token, body: { workspaceId: ws.id } })).status).toBe(403);
    // admins invite but cannot mint owners
    const invite = await call("POST", `/api/v1/workspaces/${ws.id}/members`, { token: admin.token, body: { email: `new-${crypto.randomUUID().slice(0, 6)}@test.leyra`, role: "editor" } });
    expect(invite.status).toBe(201);
    expect((await call("POST", `/api/v1/workspaces/${ws.id}/members/${viewer.id}/role`, { token: admin.token, body: { role: "owner" } })).status).toBe(403);
    expect((await call("POST", `/api/v1/workspaces/${ws.id}/members/${owner.id}/role`, { token: admin.token, body: { role: "viewer" } })).status).toBe(403);
    // role change
    const promoted = await call("POST", `/api/v1/workspaces/${ws.id}/members/${viewer.id}/role`, { token: admin.token, body: { role: "editor" } });
    expect(promoted.data.role).toBe("editor");
    expect((await call("POST", "/api/v1/pages", { token: viewer.token, body: { workspaceId: ws.id } })).status).toBe(201);
    // the last owner can't leave or be demoted
    expect((await call("DELETE", `/api/v1/workspaces/${ws.id}/members/${owner.id}`, { token: owner.token })).status).toBe(409);
    expect((await call("POST", `/api/v1/workspaces/${ws.id}/members/${owner.id}/role`, { token: owner.token, body: { role: "admin" } })).status).toBe(409);
    // members can leave
    expect((await call("DELETE", `/api/v1/workspaces/${ws.id}/members/${viewer.id}`, { token: viewer.token })).status).toBe(200);
    const members = await call("GET", `/api/v1/workspaces/${ws.id}/members`, { token: owner.token });
    expect(members.data.map((m: any) => m.userId)).not.toContain(viewer.id);
  });

  it("records an audit trail visible to admins only", async () => {
    const owner = await registerUser("auditor");
    const editor = await registerUser("editor");
    const ws = await createWorkspace(owner);
    await addMember(owner, ws.id, editor, "editor");
    await call("PATCH", `/api/v1/workspaces/${ws.id}`, { token: owner.token, body: { name: "Renamed" } });
    const log = await call("GET", `/api/v1/workspaces/${ws.id}/audit`, { token: owner.token });
    expect(log.status).toBe(200);
    const actions = log.data.map((e: any) => e.action);
    expect(actions).toContain("workspace.create");
    expect(actions).toContain("member.invite");
    expect(actions).toContain("workspace.update");
    expect((await call("GET", `/api/v1/workspaces/${ws.id}/audit`, { token: editor.token })).status).toBe(403);
  });

  it("deletes a workspace (owner only)", async () => {
    const owner = await registerUser("deleter");
    const admin = await registerUser("not-owner");
    const ws = await createWorkspace(owner);
    await addMember(owner, ws.id, admin, "admin");
    expect((await call("DELETE", `/api/v1/workspaces/${ws.id}`, { token: admin.token })).status).toBe(403);
    expect((await call("DELETE", `/api/v1/workspaces/${ws.id}`, { token: owner.token })).status).toBe(200);
    expect((await call("GET", `/api/v1/workspaces/${ws.id}`, { token: owner.token })).status).toBe(404);
  });
});
