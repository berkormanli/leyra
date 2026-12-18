import { it, expect, beforeAll } from "bun:test";
import { addMember, call, createWorkspace, describeDb, outbox, registerUser } from "./helpers";

// parity: the server registers its automation hooks at startup; `idle()` is a test hook.
const registerAutomationHooks = () => {};
const automationsService = { idle: () => call("POST", "/__test/automations/idle") };

describeDb("automations (Phase 7)", () => {
  beforeAll(() => {
    registerAutomationHooks();
  });

  const setup = async () => {
    const owner = await registerUser("autoowner");
    const ws = await createWorkspace(owner);
    const database = (await call("POST", "/api/v1/databases", { token: owner.token, body: { workspaceId: ws.id, name: "Bugs" } })).data;
    const status = (await call("POST", `/api/v1/databases/${database.id}/properties`, { token: owner.token, body: { name: "Status", type: "select", config: { options: ["New", "Triaged", "Done"] } } })).data;
    const priority = (await call("POST", `/api/v1/databases/${database.id}/properties`, { token: owner.token, body: { name: "Priority", type: "select", config: { options: ["Low", "High"] } } })).data;
    const opt = (p: { config: { options: Array<{ id: string; name: string }> } }, name: string) => p.config.options.find((o) => o.name === name)!.id;
    return { owner, ws, database, status, priority, opt };
  };

  it("validates automation definitions", async () => {
    const { owner, database } = await setup();
    const bad = await call("POST", `/api/v1/databases/${database.id}/automations`, { token: owner.token, body: { name: "x", trigger: { event: "nope" }, actions: [] } });
    expect(bad.status).toBe(400);
    expect(bad.data.details.length).toBeGreaterThanOrEqual(2);
    const unknownProp = await call("POST", `/api/v1/databases/${database.id}/automations`, {
      token: owner.token,
      body: { name: "x", trigger: { event: "entry.created" }, actions: [{ type: "set_property", propertyId: crypto.randomUUID(), value: 1 }] }
    });
    expect(unknownProp.status).toBe(400);
  });

  it("sets a default value on create and does not loop", async () => {
    const { owner, database, status, opt } = await setup();
    const created = await call("POST", `/api/v1/databases/${database.id}/automations`, {
      token: owner.token,
      body: {
        name: "Default status",
        trigger: { event: "entry.created" },
        actions: [{ type: "set_property", propertyId: status.id, value: "New" }]
      }
    });
    expect(created.status).toBe(201);
    // An "updated" automation that would fire on the automation's own write must not run.
    await call("POST", `/api/v1/databases/${database.id}/automations`, {
      token: owner.token,
      body: { name: "Echo", trigger: { event: "entry.updated", watch: [status.id] }, actions: [{ type: "set_property", propertyId: status.id, value: "Done" }] }
    });
    const entry = (await call("POST", `/api/v1/databases/${database.id}/entries`, { token: owner.token, body: { title: "Crash on save" } })).data;
    await automationsService.idle();
    const after = await call("GET", `/api/v1/databases/${database.id}/entries/${entry.id}`, { token: owner.token });
    expect(after.data.values[status.id]).toBe(opt(status, "New"));
    const runs = await call("GET", `/api/v1/automations/${created.data.id}/runs`, { token: owner.token });
    expect(runs.data.map((r: { status: string }) => r.status)).toEqual(["success"]);
  });

  it("filters by conditions and watched properties, creates pages and emails members", async () => {
    const { owner, ws, database, status, priority } = await setup();
    const teammate = await registerUser("autoteammate");
    await addMember(owner, ws.id, teammate, "editor");
    const auto = await call("POST", `/api/v1/databases/${database.id}/automations`, {
      token: owner.token,
      body: {
        name: "Escalate",
        trigger: { event: "entry.updated", watch: [priority.id], conditions: [{ propertyId: priority.id, op: "equals", value: "High" }] },
        actions: [
          { type: "create_page", title: "Incident: {{title}}" },
          { type: "send_email", userId: teammate.id, subject: "Escalated: {{title}} ({{Priority}})" },
          { type: "set_property", propertyId: status.id, value: "Triaged" }
        ]
      }
    });
    expect(auto.status).toBe(201);
    const entry = (await call("POST", `/api/v1/databases/${database.id}/entries`, { token: owner.token, body: { title: "Data loss" } })).data;
    await call("PATCH", `/api/v1/databases/${database.id}/entries/${entry.id}`, { token: owner.token, body: { title: "Data loss!" } });
    await call("PATCH", `/api/v1/databases/${database.id}/entries/${entry.id}`, { token: owner.token, body: { values: { Priority: "Low" } } });
    await automationsService.idle();
    expect((await call("GET", `/api/v1/automations/${auto.data.id}/runs`, { token: owner.token })).data).toEqual([]);

    await call("PATCH", `/api/v1/databases/${database.id}/entries/${entry.id}`, { token: owner.token, body: { values: { Priority: "High" } } });
    await automationsService.idle();
    const pages = await call("GET", `/api/v1/pages?workspaceId=${ws.id}`, { token: owner.token });
    expect(pages.data.map((p: { title: string }) => p.title)).toContain("Incident: Data loss!");
    expect((await outbox()).some((m) => m.to === teammate.email && m.subject === "Escalated: Data loss! (High)")).toBe(true);
    const updated = await call("GET", `/api/v1/databases/${database.id}/entries/${entry.id}`, { token: owner.token });
    expect(updated.data.values[status.id]).toBeString();

    // disabling stops it
    await call("PATCH", `/api/v1/automations/${auto.data.id}`, { token: owner.token, body: { enabled: false } });
    await call("PATCH", `/api/v1/databases/${database.id}/entries/${entry.id}`, { token: owner.token, body: { values: { Priority: "Low" } } });
    await call("PATCH", `/api/v1/databases/${database.id}/entries/${entry.id}`, { token: owner.token, body: { values: { Priority: "High" } } });
    await automationsService.idle();
    expect((await call("GET", `/api/v1/automations/${auto.data.id}/runs`, { token: owner.token })).data).toHaveLength(1);
  });

  it("only lets editors manage automations and rejects non-member email targets", async () => {
    const { owner, ws, database, status } = await setup();
    const viewer = await registerUser("autoviewer");
    const stranger = await registerUser("autostranger");
    await addMember(owner, ws.id, viewer, "viewer");
    expect((await call("GET", `/api/v1/databases/${database.id}/automations`, { token: viewer.token })).status).toBe(200);
    const denied = await call("POST", `/api/v1/databases/${database.id}/automations`, {
      token: viewer.token,
      body: { name: "x", trigger: { event: "entry.created" }, actions: [{ type: "set_property", propertyId: status.id, value: "New" }] }
    });
    expect(denied.status).toBe(403);
    const leak = await call("POST", `/api/v1/databases/${database.id}/automations`, {
      token: owner.token,
      body: { name: "x", trigger: { event: "entry.created" }, actions: [{ type: "send_email", userId: stranger.id, subject: "hi" }] }
    });
    expect(leak.status).toBe(400);
  });
});
