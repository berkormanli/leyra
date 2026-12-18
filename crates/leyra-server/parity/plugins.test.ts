import { describe, it, expect, beforeAll } from "bun:test";
import { buildExamplePlugin, inspectPluginModule, toBase64 } from "@leyra/shared";
import { addMember, call, createWorkspace, describeDb, registerUser } from "./helpers";

// parity: the sandbox runs in the server (wasmi); these stand in for the direct imports.
const runInSandbox = async (wasm: Uint8Array, input: unknown, timeoutMs?: number) =>
  (await call("POST", "/__test/plugins/sandbox", { body: { wasm: toBase64(wasm), input, timeoutMs } })).data;
const registerPluginHooks = () => {};
const pluginsService = { idle: () => call("POST", "/__test/plugins/idle") };

describe("plugin sandbox", () => {
  it("statically rejects modules outside the ABI", () => {
    expect(inspectPluginModule(buildExamplePlugin({ forbiddenImport: "fetch" })).errors).toContain("forbidden import env.fetch");
    expect(inspectPluginModule(new Uint8Array([1, 2, 3])).ok).toBe(false);
    expect(inspectPluginModule(buildExamplePlugin()).ok).toBe(true);
  });

  it("runs handle() with only the host ABI and returns emitted actions and logs", async () => {
    const outcome = await runInSandbox(buildExamplePlugin({ logs: ["hello"], echoInput: true, actions: [{ type: "create_page", title: "t" }] }), { event: "manual", n: 1 });
    expect(outcome.status).toBe("success");
    expect(outcome.logs).toEqual(["hello", '{"event":"manual","n":1}']);
    expect(outcome.emitted).toEqual(['{"type":"create_page","title":"t"}']);
  });

  it("kills runaway plugins at the time budget", async () => {
    const started = performance.now();
    const outcome = await runInSandbox(buildExamplePlugin({ spin: true }), {}, 300);
    expect(outcome.status).toBe("timeout");
    expect(performance.now() - started).toBeLessThan(2000);
  });

  it("caps emitted actions", async () => {
    const outcome = await runInSandbox(buildExamplePlugin({ actions: Array.from({ length: 25 }, (_, i) => ({ type: "create_page", title: `p${i}` })) }), {});
    expect(outcome.emitted).toHaveLength(20);
    expect(outcome.rejected).toBe(5);
  });
});

describeDb("plugins API (Phase 8)", () => {
  beforeAll(() => {
    registerPluginHooks();
  });

  const install = (token: string, workspaceId: string, manifest: Record<string, unknown>, wasm: Uint8Array) =>
    call("POST", `/api/v1/workspaces/${workspaceId}/plugins`, { token, body: { manifest, wasm: toBase64(wasm) } });

  it("validates installs and restricts management to admins", async () => {
    const owner = await registerUser("plugowner");
    const editor = await registerUser("plugeditor");
    const ws = await createWorkspace(owner);
    await addMember(owner, ws.id, editor, "editor");
    const manifest = { name: "Hello", version: "1.0.0", events: ["manual"], permissions: [] };
    expect((await install(editor.token, ws.id, manifest, buildExamplePlugin())).status).toBe(403);
    const forbidden = await install(owner.token, ws.id, manifest, buildExamplePlugin({ forbiddenImport: "fetch" }));
    expect(forbidden.status).toBe(400);
    expect(forbidden.data.details).toContain("forbidden import env.fetch");
    const badManifest = await install(owner.token, ws.id, { name: "", version: "one", events: ["boom"], permissions: ["root"] }, buildExamplePlugin());
    expect(badManifest.data.details.length).toBe(4);
    const ok = await install(owner.token, ws.id, manifest, buildExamplePlugin());
    expect(ok.status).toBe(201);
    expect(ok.data.wasm).toBeUndefined();
    expect(ok.data.sha256).toHaveLength(64);
    expect((await install(owner.token, ws.id, manifest, buildExamplePlugin())).status).toBe(409);
    const list = await call("GET", `/api/v1/workspaces/${ws.id}/plugins`, { token: owner.token });
    expect(list.data.map((p: { name: string }) => p.name)).toEqual(["Hello"]);
    expect((await call("GET", `/api/v1/workspaces/${ws.id}/plugins`, { token: editor.token })).status).toBe(403);
  });

  it("applies granted actions on entry events and denies the rest", async () => {
    const owner = await registerUser("plugrun");
    const ws = await createWorkspace(owner);
    const database = (await call("POST", "/api/v1/databases", { token: owner.token, body: { workspaceId: ws.id, name: "Leads" } })).data;
    const stage = (await call("POST", `/api/v1/databases/${database.id}/properties`, { token: owner.token, body: { name: "Stage", type: "select", config: { options: ["New", "Won"] } } })).data;
    const wasm = buildExamplePlugin({
      logs: ["triaging"],
      actions: [
        { type: "set_property", propertyId: stage.id, value: "New" },
        { type: "create_page", title: "Lead: {{entry.title}}" },
        { type: "send_email", userId: owner.id, subject: "new lead" }
      ]
    });
    const plugin = (
      await install(owner.token, ws.id, { name: "Lead triage", version: "1.0.0", events: ["entry.created"], permissions: ["entries:read", "entries:write", "pages:write"], databases: [database.id] }, wasm)
    ).data;

    const entry = (await call("POST", `/api/v1/databases/${database.id}/entries`, { token: owner.token, body: { title: "Acme" } })).data;
    await pluginsService.idle();
    const after = await call("GET", `/api/v1/databases/${database.id}/entries/${entry.id}`, { token: owner.token });
    expect(after.data.values[stage.id]).toBe(stage.config.options[0].id);
    const pages = await call("GET", `/api/v1/pages?workspaceId=${ws.id}`, { token: owner.token });
    expect(pages.data.map((p: { title: string }) => p.title)).toContain("Lead: Acme");

    const runs = await call("GET", `/api/v1/plugins/${plugin.id}/runs`, { token: owner.token });
    expect(runs.data).toHaveLength(1);
    expect(runs.data[0].status).toBe("success");
    expect(runs.data[0].logs).toEqual(["triaging"]);
    expect(runs.data[0].actions.map((a: { outcome: string }) => a.outcome)).toEqual(["applied", "applied", "denied"]);

    // the plugin's own write (set_property) did not re-trigger anything
    expect(runs.data).toHaveLength(1);

    // other databases are out of scope
    const other = (await call("POST", "/api/v1/databases", { token: owner.token, body: { workspaceId: ws.id, name: "Other" } })).data;
    await call("POST", `/api/v1/databases/${other.id}/entries`, { token: owner.token, body: { title: "x" } });
    await pluginsService.idle();
    expect((await call("GET", `/api/v1/plugins/${plugin.id}/runs`, { token: owner.token })).data).toHaveLength(1);

    // disabling stops dispatch
    await call("PATCH", `/api/v1/plugins/${plugin.id}`, { token: owner.token, body: { enabled: false } });
    await call("POST", `/api/v1/databases/${database.id}/entries`, { token: owner.token, body: { title: "Beta" } });
    await pluginsService.idle();
    expect((await call("GET", `/api/v1/plugins/${plugin.id}/runs`, { token: owner.token })).data).toHaveLength(1);
  });

  it("supports manual dry runs, hides entry data without entries:read, and records timeouts", async () => {
    const owner = await registerUser("plugmanual");
    const ws = await createWorkspace(owner);
    const echo = (
      await install(owner.token, ws.id, { name: "Echo", version: "0.1.0", events: ["manual"], permissions: ["pages:write"], config: { greeting: "hi" } }, buildExamplePlugin({ echoInput: true, actions: [{ type: "create_page", title: "From plugin" }] }))
    ).data;
    const dry = await call("POST", `/api/v1/plugins/${echo.id}/run`, { token: owner.token, body: { dryRun: true, payload: { a: 1 } } });
    expect(dry.status).toBe(200);
    expect(dry.data.status).toBe("success");
    expect(dry.data.actions[0].outcome).toBe("dry-run");
    const input = JSON.parse(dry.data.logs[0]);
    expect(input).toMatchObject({ event: "manual", workspaceId: ws.id, config: { greeting: "hi" }, payload: { a: 1 } });
    const pages = await call("GET", `/api/v1/pages?workspaceId=${ws.id}`, { token: owner.token });
    expect(pages.data.map((p: { title: string }) => p.title)).not.toContain("From plugin");

    const spin = (await install(owner.token, ws.id, { name: "Spin", version: "0.1.0", events: ["manual"], permissions: [] }, buildExamplePlugin({ spin: true }))).data;
    const timedOut = await call("POST", `/api/v1/plugins/${spin.id}/run`, { token: owner.token, body: {} });
    expect(timedOut.data.status).toBe("timeout");
    // the API stays responsive after killing the sandbox
    expect((await call("GET", "/api/v1/workspaces", { token: owner.token })).status).toBe(200);

    expect((await call("DELETE", `/api/v1/plugins/${spin.id}`, { token: owner.token })).status).toBe(200);
    const audit = await call("GET", `/api/v1/workspaces/${ws.id}/audit`, { token: owner.token });
    expect(audit.data.map((e: { action: string }) => e.action)).toEqual(expect.arrayContaining(["plugin.install", "plugin.uninstall"]));
  });

  it("rejects databases from other workspaces in the manifest", async () => {
    const owner = await registerUser("plugscope");
    const ws = await createWorkspace(owner);
    const otherWs = await createWorkspace(owner, "Other");
    const foreign = (await call("POST", "/api/v1/databases", { token: owner.token, body: { workspaceId: otherWs.id, name: "F" } })).data;
    const res = await install(owner.token, ws.id, { name: "Scoped", version: "1.0.0", events: ["entry.created"], permissions: [], databases: [foreign.id] }, buildExamplePlugin());
    expect(res.status).toBe(400);
  });
});
