import { it, expect } from "bun:test";
import { addMember, call, createWorkspace, describeDb, registerUser } from "./helpers";

describeDb("databases", () => {
  const setup = async () => {
    const owner = await registerUser("dbowner");
    const ws = await createWorkspace(owner);
    const database = (await call("POST", "/api/v1/databases", { token: owner.token, body: { workspaceId: ws.id, name: "Tasks" } })).data;
    const status = (
      await call("POST", `/api/v1/databases/${database.id}/properties`, {
        token: owner.token,
        body: { name: "Status", type: "select", config: { options: ["Todo", "Doing", "Done"] } }
      })
    ).data;
    const points = (await call("POST", `/api/v1/databases/${database.id}/properties`, { token: owner.token, body: { name: "Points", type: "number" } })).data;
    return { owner, ws, database, status, points };
  };

  it("creates a database with a default view and typed properties", async () => {
    const { owner, database, status } = await setup();
    const full = await call("GET", `/api/v1/databases/${database.id}`, { token: owner.token });
    expect(full.data.views.map((v: any) => v.type)).toEqual(["table"]);
    expect(full.data.properties.map((p: any) => p.name)).toEqual(["Status", "Points"]);
    expect(status.config.options.map((o: any) => o.name)).toEqual(["Todo", "Doing", "Done"]);
    expect(status.config.options.every((o: any) => typeof o.id === "string")).toBe(true);
    expect((await call("POST", `/api/v1/databases/${database.id}/properties`, { token: owner.token, body: { name: "status", type: "text" } })).status).toBe(409);
    expect((await call("POST", `/api/v1/databases/${database.id}/properties`, { token: owner.token, body: { name: "X", type: "hologram" } })).status).toBe(400);
  });

  it("validates entry values and applies view filters/sorts", async () => {
    const { owner, database, status, points } = await setup();
    const bad = await call("POST", `/api/v1/databases/${database.id}/entries`, { token: owner.token, body: { title: "Bad", values: { Points: "lots" } } });
    expect(bad.status).toBe(400);
    expect(bad.data.details[0]).toContain("Points");

    for (const [title, s, p] of [["A", "Done", 3], ["B", "Todo", 8], ["C", "Doing", 5]] as const) {
      const res = await call("POST", `/api/v1/databases/${database.id}/entries`, { token: owner.token, body: { title, values: { Status: s, [points.id]: p } } });
      expect(res.status).toBe(201);
    }
    const all = await call("GET", `/api/v1/databases/${database.id}/entries`, { token: owner.token });
    expect(all.data.map((e: any) => e.title)).toEqual(["A", "B", "C"]);
    const doneId = status.config.options.find((o: any) => o.name === "Done").id;
    expect(all.data[0].values[status.id]).toBe(doneId);

    const view = (
      await call("POST", `/api/v1/databases/${database.id}/views`, {
        token: owner.token,
        body: { name: "Big", type: "table", config: { filters: [{ propertyId: points.id, op: "gte", value: 5 }], sorts: [{ propertyId: points.id, direction: "desc" }] } }
      })
    ).data;
    const filtered = await call("GET", `/api/v1/databases/${database.id}/entries?viewId=${view.id}`, { token: owner.token });
    expect(filtered.data.map((e: any) => e.title)).toEqual(["B", "C"]);
    const adhoc = await call("GET", `/api/v1/databases/${database.id}/entries?config=${encodeURIComponent(JSON.stringify({ sortBy: "Status" }))}`, { token: owner.token });
    expect(adhoc.data.map((e: any) => e.title)).toEqual(["B", "C", "A"]);

    const entry = all.data[1];
    const patched = await call("PATCH", `/api/v1/databases/${database.id}/entries/${entry.id}`, { token: owner.token, body: { title: "B2", values: { Status: null } } });
    expect(patched.data.title).toBe("B2");
    expect(patched.data.values[status.id]).toBeNull();
    expect(patched.data.values[points.id]).toBe(8);
    expect((await call("DELETE", `/api/v1/databases/${database.id}/entries/${entry.id}`, { token: owner.token })).status).toBe(200);
    expect((await call("GET", `/api/v1/databases/${database.id}/entries/${entry.id}`, { token: owner.token })).status).toBe(404);
  });

  it("manages views and per-user preferred view", async () => {
    const { owner, database, status } = await setup();
    const board = (await call("POST", `/api/v1/databases/${database.id}/views`, { token: owner.token, body: { name: "Board", type: "board", config: { groupBy: status.id } } })).data;
    const upserted = await call("POST", `/api/v1/databases/${database.id}/views`, { token: owner.token, body: { name: "Board", type: "gallery", config: {} } });
    expect(upserted.data.id).toBe(board.id);
    expect(upserted.data.type).toBe("gallery");
    const renamed = await call("PATCH", `/api/v1/databases/${database.id}/views/${board.id}`, { token: owner.token, body: { name: "Cards" } });
    expect(renamed.data.name).toBe("Cards");
    await call("POST", `/api/v1/databases/${database.id}/views/${board.id}/select`, { token: owner.token });
    const views = await call("GET", `/api/v1/databases/${database.id}/views`, { token: owner.token });
    expect(views.data.preferredViewId).toBe(board.id);
    const table = views.data.views.find((v: any) => v.type === "table");
    expect((await call("DELETE", `/api/v1/databases/${database.id}/views/${table.id}`, { token: owner.token })).status).toBe(200);
    expect((await call("DELETE", `/api/v1/databases/${database.id}/views/${board.id}`, { token: owner.token })).status).toBe(409);
  });

  it("supports relations and clears values on property type change", async () => {
    const { owner, ws, database, points } = await setup();
    const people = (await call("POST", "/api/v1/databases", { token: owner.token, body: { workspaceId: ws.id, name: "People" } })).data;
    const ada = (await call("POST", `/api/v1/databases/${people.id}/entries`, { token: owner.token, body: { title: "Ada" } })).data;
    const rel = (await call("POST", `/api/v1/databases/${database.id}/properties`, { token: owner.token, body: { name: "Owner", type: "relation", config: { dbId: people.id } } })).data;
    const task = await call("POST", `/api/v1/databases/${database.id}/entries`, { token: owner.token, body: { title: "T", values: { [rel.id]: [ada.id], [points.id]: 2 } } });
    expect(task.data.values[rel.id]).toEqual([ada.id]);
    const badRel = await call("POST", `/api/v1/databases/${database.id}/entries`, { token: owner.token, body: { title: "T2", values: { [rel.id]: [crypto.randomUUID()] } } });
    expect(badRel.status).toBe(400);

    await call("PATCH", `/api/v1/databases/${database.id}/properties/${points.id}`, { token: owner.token, body: { type: "text" } });
    const after = await call("GET", `/api/v1/databases/${database.id}/entries/${task.data.id}`, { token: owner.token });
    expect(after.data.values[points.id]).toBeUndefined();
    expect((await call("DELETE", `/api/v1/databases/${database.id}/properties/${rel.id}`, { token: owner.token })).status).toBe(200);
  });

  it("restricts writes to editors", async () => {
    const { owner, ws, database } = await setup();
    const viewer = await registerUser("dbviewer");
    const outsider = await registerUser("dboutsider");
    await addMember(owner, ws.id, viewer, "viewer");
    expect((await call("GET", `/api/v1/databases/${database.id}/entries`, { token: viewer.token })).status).toBe(200);
    expect((await call("POST", `/api/v1/databases/${database.id}/entries`, { token: viewer.token, body: { title: "x" } })).status).toBe(403);
    expect((await call("GET", `/api/v1/databases/${database.id}`, { token: outsider.token })).status).toBe(404);
    expect((await call("DELETE", `/api/v1/databases/${database.id}`, { token: owner.token })).status).toBe(200);
  });
});
