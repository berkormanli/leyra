<script lang="ts">
  import { onMount } from "svelte";
  import { buildExamplePlugin, PLUGIN_EVENTS, PLUGIN_PERMISSIONS } from "@leyra/shared";
  import { pluginsApi, type InstalledPlugin, type PluginRun, type PluginRunResult } from "$lib/api";
  import { toast } from "./toast";

  export let workspaceId: string;

  let plugins: InstalledPlugin[] = [];
  let runs: Record<string, PluginRun[]> = {};
  let lastResult: Record<string, PluginRunResult> = {};
  let manifestText = JSON.stringify({ name: "My plugin", version: "1.0.0", events: ["manual"], permissions: [] }, null, 2);
  let wasmFile: File | null = null;
  let installing = false;

  const load = async () => {
    plugins = await pluginsApi.list(workspaceId).catch(() => []);
  };
  onMount(load);

  const errorText = (err: unknown) => {
    const details = (err as { details?: string[] }).details;
    return details?.length ? details.join("; ") : (err as Error).message;
  };

  const install = async () => {
    if (!wasmFile) return toast.error("Choose a .wasm module");
    let manifest: unknown;
    try {
      manifest = JSON.parse(manifestText);
    } catch {
      return toast.error("Manifest is not valid JSON");
    }
    installing = true;
    try {
      await pluginsApi.install(workspaceId, manifest, new Uint8Array(await wasmFile.arrayBuffer()));
      toast.success("Plugin installed");
      await load();
    } catch (err) {
      toast.error(errorText(err));
    } finally {
      installing = false;
    }
  };

  /** Installs a small built-in example: on manual runs it creates a page and logs its input. */
  const installExample = async () => {
    const wasm = buildExamplePlugin({
      logs: ["Hello from the Leyra sandbox"],
      echoInput: true,
      actions: [{ type: "create_page", title: "Created by a sandboxed plugin", markdown: "This page was created by the **Hello plugin** example." }]
    });
    try {
      await pluginsApi.install(workspaceId, { name: "Hello plugin", version: "1.0.0", description: "Example: logs its input and creates a page.", events: ["manual"], permissions: ["pages:write"] }, wasm);
      toast.success("Example plugin installed");
      await load();
    } catch (err) {
      toast.error(errorText(err));
    }
  };

  const toggle = async (p: InstalledPlugin) => {
    await pluginsApi.update(p.id, { enabled: !p.enabled }).catch((err) => toast.error(errorText(err)));
    await load();
  };

  const remove = async (p: InstalledPlugin) => {
    if (!confirm(`Uninstall ${p.name}?`)) return;
    await pluginsApi.remove(p.id).catch((err) => toast.error(errorText(err)));
    await load();
  };

  const run = async (p: InstalledPlugin, dryRun: boolean) => {
    try {
      lastResult = { ...lastResult, [p.id]: await pluginsApi.run(p.id, { dryRun }) };
      runs = { ...runs, [p.id]: await pluginsApi.runs(p.id) };
    } catch (err) {
      toast.error(errorText(err));
    }
  };

  const showRuns = async (p: InstalledPlugin) => {
    runs = { ...runs, [p.id]: await pluginsApi.runs(p.id).catch(() => []) };
  };
</script>

<section class="plugins">
  <p class="muted">
    Plugins are WebAssembly modules that run in an isolated sandbox: no network, files or clock — only the Leyra host API, a 4&nbsp;MiB memory cap and a 1&nbsp;s
    time budget per run. Actions they emit are applied only when the manifest grants the permission. Supported events: {PLUGIN_EVENTS.join(", ")}; permissions:
    {PLUGIN_PERMISSIONS.join(", ")}.
  </p>

  {#each plugins as p (p.id)}
    <div class="plugin" class:off={!p.enabled}>
      <div class="row">
        <div>
          <strong>{p.name}</strong> <span class="faint">v{p.version} · {(p.size / 1024).toFixed(1)} KB · sha256 {p.sha256.slice(0, 12)}…</span>
          {#if p.manifest.description}<div class="small muted">{p.manifest.description}</div>{/if}
        </div>
        <label class="small"><input type="checkbox" checked={p.enabled} on:change={() => toggle(p)} /> enabled</label>
      </div>
      <div class="small">
        Events: {p.manifest.events.join(", ")} · Permissions: {p.manifest.permissions.length ? p.manifest.permissions.join(", ") : "none"}
      </div>
      <div class="row actions">
        {#if p.manifest.events.includes("manual")}
          <button class="btn btn-sm" disabled={!p.enabled} on:click={() => run(p, true)}>Dry run</button>
          <button class="btn btn-sm" disabled={!p.enabled} on:click={() => run(p, false)}>Run</button>
        {/if}
        <button class="btn btn-sm btn-ghost" on:click={() => showRuns(p)}>Run log</button>
        <button class="btn btn-sm btn-ghost btn-danger" on:click={() => remove(p)}>Uninstall</button>
      </div>
      {#if lastResult[p.id]}
        {@const r = lastResult[p.id]}
        <div class="result small" class:err={r.status !== "success"}>
          <div>Last run: <strong>{r.status}</strong> in {r.durationMs} ms{r.error ? ` — ${r.error}` : ""}</div>
          {#each r.logs as line}<code class="log">{line}</code>{/each}
          {#each r.actions as a}<div>→ {a.outcome}: <code class="log">{a.raw}</code>{a.error ? ` (${a.error})` : ""}</div>{/each}
        </div>
      {/if}
      {#if runs[p.id]}
        <ul class="small runs">
          {#each runs[p.id] as run (run.id)}
            <li class:err={run.status !== "success"}>{new Date(run.createdAt).toLocaleString()} · {run.event} · {run.status} · {run.durationMs} ms{run.error ? ` — ${run.error}` : ""}</li>
          {:else}
            <li class="faint">No runs yet</li>
          {/each}
        </ul>
      {/if}
    </div>
  {:else}
    <p class="faint">No plugins installed.</p>
  {/each}

  <div class="card">
    <h3>Install a plugin</h3>
    <label class="small">Manifest (JSON)<textarea class="input mono" rows="7" bind:value={manifestText} aria-label="Plugin manifest" /></label>
    <label class="small">Module (.wasm)<input type="file" accept=".wasm,application/wasm" on:change={(e) => (wasmFile = e.currentTarget.files?.[0] ?? null)} aria-label="Plugin module" /></label>
    <div class="row">
      <button class="btn btn-primary btn-sm" disabled={installing} on:click={install}>Install</button>
      <button class="btn btn-sm" on:click={installExample}>Install example plugin</button>
    </div>
  </div>
</section>

<style>
  .plugins {
    display: grid;
    gap: 12px;
  }
  .plugin,
  .card {
    border: 1px solid var(--border);
    border-radius: var(--radius);
    padding: 10px 12px;
    display: grid;
    gap: 6px;
  }
  .plugin.off {
    opacity: 0.6;
  }
  .row {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 8px;
  }
  .actions {
    justify-content: flex-start;
  }
  .small {
    font-size: 13px;
  }
  .result {
    background: var(--bg-soft);
    border-radius: var(--radius);
    padding: 8px;
    display: grid;
    gap: 4px;
  }
  .err {
    color: var(--danger);
  }
  .log {
    display: block;
    white-space: pre-wrap;
    word-break: break-all;
    color: var(--text);
  }
  .runs {
    margin: 0;
    padding-left: 18px;
  }
  .mono {
    font-family: var(--mono);
    font-size: 12px;
  }
  h3 {
    margin: 0;
    font-size: 14px;
  }
  label {
    display: grid;
    gap: 4px;
  }
</style>
