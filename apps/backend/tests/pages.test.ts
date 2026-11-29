import { it, expect } from "bun:test";
import { addMember, call, createWorkspace, describeDb, registerUser } from "./helpers";

describeDb("pages", () => {
  it("creates pages from templates and markdown, lists and reads them", async () => {
    const owner = await registerUser("pages");
    const ws = await createWorkspace(owner);
    const fromTemplate = await call("POST", "/api/v1/pages", { token: owner.token, body: { workspaceId: ws.id, templateId: "builtin:meeting-notes" } });
    expect(fromTemplate.status).toBe(201);
    expect(fromTemplate.data.title).toBe("Meeting notes");
    const blocks = await call("GET", `/api/v1/pages/${fromTemplate.data.id}/blocks`, { token: owner.token });
    expect(blocks.data.map((b: any) => b.type)).toContain("todo");

    const md = await call("POST", "/api/v1/pages", { token: owner.token, body: { workspaceId: ws.id, title: "Notes", markdown: "# Hi\n- one\n- two" } });
    const mdBlocks = await call("GET", `/api/v1/pages/${md.data.id}/blocks`, { token: owner.token });
    expect(mdBlocks.data.map((b: any) => b.type)).toEqual(["heading", "bulleted_list", "bulleted_list"]);

    const list = await call("GET", `/api/v1/pages?workspaceId=${ws.id}`, { token: owner.token });
    expect(list.data.length).toBe(3);
    const got = await call("GET", `/api/v1/pages/${md.data.id}`, { token: owner.token });
    expect(got.data.role).toBe("owner");
    expect(got.data.snapshot).toBeUndefined();
  });

  it("updates with optimistic versions and prevents parent cycles", async () => {
    const owner = await registerUser("versions");
    const ws = await createWorkspace(owner);
    const parent = (await call("POST", "/api/v1/pages", { token: owner.token, body: { workspaceId: ws.id, title: "Parent" } })).data;
    const child = (await call("POST", "/api/v1/pages", { token: owner.token, body: { workspaceId: ws.id, title: "Child", parentId: parent.id } })).data;
    expect(child.parentId).toBe(parent.id);

    const renamed = await call("PATCH", `/api/v1/pages/${parent.id}`, { token: owner.token, body: { title: "Renamed", version: parent.version } });
    expect(renamed.status).toBe(200);
    expect(renamed.data.version).toBe(parent.version + 1);
    const stale = await call("PATCH", `/api/v1/pages/${parent.id}`, { token: owner.token, body: { title: "Stale", version: parent.version } });
    expect(stale.status).toBe(409);

    const cycle = await call("PATCH", `/api/v1/pages/${parent.id}`, { token: owner.token, body: { parentId: child.id } });
    expect(cycle.status).toBe(400);
  });

  it("appends/replaces blocks over REST and exports markdown", async () => {
    const owner = await registerUser("blocks");
    const ws = await createWorkspace(owner);
    const page = (await call("POST", "/api/v1/pages", { token: owner.token, body: { workspaceId: ws.id, title: "Doc", markdown: "first" } })).data;
    const appended = await call("POST", `/api/v1/pages/${page.id}/blocks`, {
      token: owner.token,
      body: { blocks: [{ type: "todo", props: { text: "task", done: true } }, { type: "bogus", props: { evil: 1 } }] }
    });
    expect(appended.status).toBe(200);
    expect(appended.data.map((b: any) => b.type)).toEqual(["paragraph", "todo", "paragraph"]);
    expect(appended.data[2].props.evil).toBeUndefined();

    const replaced = await call("POST", `/api/v1/pages/${page.id}/blocks`, { token: owner.token, body: { mode: "replace", markdown: "# Only\n[x] done" } });
    expect(replaced.data.map((b: any) => b.type)).toEqual(["heading", "todo"]);

    const exported = await call("GET", `/api/v1/pages/${page.id}/export`, { token: owner.token });
    expect(exported.headers.get("content-type")).toContain("text/markdown");
    expect(exported.data).toBe("# Doc\n\n# Only\n[x] done\n");
  });

  it("archives to trash, restores and permanently deletes", async () => {
    const owner = await registerUser("trash");
    const ws = await createWorkspace(owner);
    const parent = (await call("POST", "/api/v1/pages", { token: owner.token, body: { workspaceId: ws.id, title: "P" } })).data;
    await call("POST", "/api/v1/pages", { token: owner.token, body: { workspaceId: ws.id, title: "C", parentId: parent.id } });
    const archived = await call("DELETE", `/api/v1/pages/${parent.id}`, { token: owner.token });
    expect(archived.data.archived).toBe(2);
    const trash = await call("GET", `/api/v1/workspaces/${ws.id}/trash`, { token: owner.token });
    expect(trash.data.map((p: any) => p.id)).toEqual([parent.id]);
    const live = await call("GET", `/api/v1/pages?workspaceId=${ws.id}`, { token: owner.token });
    expect(live.data.some((p: any) => p.id === parent.id)).toBe(false);

    expect((await call("POST", `/api/v1/pages/${parent.id}/restore`, { token: owner.token })).data.restored).toBe(2);
    expect((await call("DELETE", `/api/v1/pages/${parent.id}?permanent=true`, { token: owner.token })).data.deleted).toBe(2);
    expect((await call("GET", `/api/v1/pages/${parent.id}`, { token: owner.token })).status).toBe(404);
  });

  it("saves and restores versions", async () => {
    const owner = await registerUser("history");
    const ws = await createWorkspace(owner);
    const page = (await call("POST", "/api/v1/pages", { token: owner.token, body: { workspaceId: ws.id, markdown: "version one" } })).data;
    const saved = await call("POST", `/api/v1/pages/${page.id}/versions`, { token: owner.token, body: { label: "v1" } });
    expect(saved.status).toBe(201);
    await call("POST", `/api/v1/pages/${page.id}/blocks`, { token: owner.token, body: { mode: "replace", markdown: "version two" } });
    const versions = await call("GET", `/api/v1/pages/${page.id}/versions`, { token: owner.token });
    expect(versions.data.some((v: any) => v.revision === "v1")).toBe(true);
    const detail = await call("GET", `/api/v1/pages/${page.id}/versions/${saved.data.id}`, { token: owner.token });
    expect(detail.data.plaintext).toBe("version one");
    const restored = await call("POST", `/api/v1/pages/${page.id}/versions/${saved.data.id}/restore`, { token: owner.token });
    expect(restored.data.map((b: any) => b.props.text)).toEqual(["version one"]);
  });

  it("shares a single page with a guest and enforces page roles", async () => {
    const owner = await registerUser("sharer");
    const guest = await registerUser("guest");
    const viewer = await registerUser("pviewer");
    const ws = await createWorkspace(owner);
    await addMember(owner, ws.id, viewer, "viewer");
    const page = (await call("POST", "/api/v1/pages", { token: owner.token, body: { workspaceId: ws.id, title: "Shared" } })).data;
    const sub = (await call("POST", "/api/v1/pages", { token: owner.token, body: { workspaceId: ws.id, title: "Sub", parentId: page.id } })).data;
    const other = (await call("POST", "/api/v1/pages", { token: owner.token, body: { workspaceId: ws.id, title: "Private" } })).data;

    expect((await call("GET", `/api/v1/pages/${page.id}`, { token: guest.token })).status).toBe(404);
    const grant = await call("POST", `/api/v1/pages/${page.id}/permissions`, { token: owner.token, body: { email: guest.email, role: "editor" } });
    expect(grant.status).toBe(201);
    expect((await call("GET", `/api/v1/pages/${page.id}`, { token: guest.token })).data.role).toBe("editor");
    // grants inherit to subpages, not siblings
    expect((await call("GET", `/api/v1/pages/${sub.id}`, { token: guest.token })).status).toBe(200);
    expect((await call("GET", `/api/v1/pages/${other.id}`, { token: guest.token })).status).toBe(404);
    expect((await call("PATCH", `/api/v1/pages/${page.id}`, { token: guest.token, body: { title: "Guest edit" } })).status).toBe(200);
    // workspace viewers stay read-only
    expect((await call("PATCH", `/api/v1/pages/${page.id}`, { token: viewer.token, body: { title: "nope" } })).status).toBe(403);
    expect((await call("POST", `/api/v1/pages/${page.id}/blocks`, { token: viewer.token, body: { blocks: [] } })).status).toBe(403);

    await call("DELETE", `/api/v1/pages/${page.id}/permissions/${guest.id}`, { token: owner.token });
    expect((await call("GET", `/api/v1/pages/${page.id}`, { token: guest.token })).status).toBe(404);
  });

  it("saves pages as workspace templates", async () => {
    const owner = await registerUser("templater");
    const ws = await createWorkspace(owner);
    const page = (await call("POST", "/api/v1/pages", { token: owner.token, body: { workspaceId: ws.id, title: "Weekly", markdown: "## Wins\n## Blockers" } })).data;
    const tpl = await call("POST", `/api/v1/workspaces/${ws.id}/templates`, { token: owner.token, body: { pageId: page.id, name: "Weekly sync" } });
    expect(tpl.status).toBe(201);
    const list = await call("GET", `/api/v1/workspaces/${ws.id}/templates`, { token: owner.token });
    expect(list.data.find((t: any) => t.id === tpl.data.id)?.blockCount).toBe(2);
    expect(list.data.some((t: any) => t.builtin)).toBe(true);
    const fromTpl = await call("POST", "/api/v1/pages", { token: owner.token, body: { workspaceId: ws.id, templateId: tpl.data.id } });
    const blocks = await call("GET", `/api/v1/pages/${fromTpl.data.id}/blocks`, { token: owner.token });
    expect(blocks.data.map((b: any) => b.props.text)).toEqual(["Wins", "Blockers"]);
  });
});
