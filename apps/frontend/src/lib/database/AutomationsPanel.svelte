<script lang="ts">
  import { onMount } from "svelte";
  import { FILTER_OPS, TITLE_KEY, type AutomationAction, type AutomationEvent, type DbProperty, type FilterRule } from "@leyra/shared";
  import { automationsApi, workspacesApi, type Automation, type AutomationRun, type Member } from "$lib/api";
  import { toast } from "$lib/components/toast";

  export let dbId: string;
  export let workspaceId: string;
  export let properties: DbProperty[] = [];
  export let editable = false;
  export let onClose: () => void;

  let automations: Automation[] = [];
  let members: Member[] = [];
  let runs: Record<string, AutomationRun[]> = {};
  let creating = false;

  // form state (one condition / one action; the API accepts several)
  let name = "";
  let event: AutomationEvent = "entry.created";
  let watch = "";
  let condProp = "";
  let condOp: FilterRule["op"] = "equals";
  let condValue = "";
  let actionType: AutomationAction["type"] = "set_property";
  let actionProp = "";
  let actionValue = "";
  let pageTitle = "Follow-up: {{title}}";
  let emailUser = "";
  let emailSubject = "{{title}} needs attention";

  const load = async () => {
    automations = await automationsApi.list(dbId).catch(() => []);
  };

  onMount(async () => {
    await load();
    members = await workspacesApi.members(workspaceId).catch(() => []);
  });

  const toggle = async (a: Automation) => {
    await automationsApi.update(a.id, { enabled: !a.enabled }).catch((err) => toast.error(err.message));
    await load();
  };

  const remove = async (a: Automation) => {
    if (!confirm(`Delete automation “${a.name}”?`)) return;
    await automationsApi.remove(a.id).catch((err) => toast.error(err.message));
    await load();
  };

  const showRuns = async (a: Automation) => {
    runs = { ...runs, [a.id]: await automationsApi.runs(a.id).catch(() => []) };
  };

  const describeTrigger = (a: Automation) => {
    const parts = [a.trigger.event === "entry.created" ? "When an entry is created" : "When an entry is updated"];
    if (a.trigger.watch?.length) parts.push(`(${a.trigger.watch.map(propName).join(", ")} changed)`);
    for (const c of a.trigger.conditions ?? []) parts.push(`and ${propName(c.propertyId)} ${c.op.replace("_", " ")} ${c.value ?? ""}`);
    return parts.join(" ");
  };
  const describeAction = (action: AutomationAction) =>
    action.type === "set_property"
      ? `set ${propName(action.propertyId)} → ${String(action.value)}`
      : action.type === "create_page"
        ? `create page “${action.title}”`
        : `email ${members.find((m) => m.userId === action.userId)?.email ?? "member"}`;
  const propName = (id: string) => (id === TITLE_KEY ? "Name" : (properties.find((p) => p.id === id)?.name ?? "?"));

  const create = async () => {
    const action: AutomationAction =
      actionType === "set_property"
        ? { type: "set_property", propertyId: actionProp, value: actionValue === "true" ? true : actionValue === "false" ? false : actionValue }
        : actionType === "create_page"
          ? { type: "create_page", title: pageTitle }
          : { type: "send_email", userId: emailUser, subject: emailSubject };
    try {
      await automationsApi.create(dbId, {
        name: name || "Automation",
        trigger: {
          event,
          ...(event === "entry.updated" && watch ? { watch: [watch] } : {}),
          ...(condProp ? { conditions: [{ propertyId: condProp, op: condOp, value: condValue }] } : {})
        },
        actions: [action]
      });
      creating = false;
      name = "";
      await load();
      toast.success("Automation created");
    } catch (err) {
      const details = (err as { details?: string[] }).details;
      toast.error(details?.join("; ") ?? (err as Error).message);
    }
  };
</script>

<aside class="panel" aria-label="Automations">
  <header>
    <h2>⚡ Automations</h2>
    <button class="btn btn-sm btn-ghost" aria-label="Close" on:click={onClose}>✕</button>
  </header>
  <p class="faint small">Run actions automatically when entries are created or change.</p>

  {#each automations as a (a.id)}
    <div class="automation" class:off={!a.enabled}>
      <div class="row">
        <strong>{a.name}</strong>
        {#if editable}
          <label class="switch"><input type="checkbox" checked={a.enabled} on:change={() => toggle(a)} /> on</label>
        {/if}
      </div>
      <div class="small">{describeTrigger(a)}</div>
      <ul class="small actions">{#each a.actions as action}<li>{describeAction(action)}</li>{/each}</ul>
      <div class="row">
        <button class="btn btn-sm btn-ghost" on:click={() => showRuns(a)}>Recent runs</button>
        {#if editable}<button class="btn btn-sm btn-ghost btn-danger" on:click={() => remove(a)}>Delete</button>{/if}
      </div>
      {#if runs[a.id]}
        <ul class="small runs">
          {#each runs[a.id] as r (r.id)}
            <li class:err={r.status === "error"}>{new Date(r.createdAt).toLocaleString()} · {r.status}{r.error ? ` — ${r.error}` : ""}</li>
          {:else}
            <li class="faint">No runs yet</li>
          {/each}
        </ul>
      {/if}
    </div>
  {:else}
    <p class="faint">No automations yet.</p>
  {/each}

  {#if editable}
    {#if creating}
      <form class="form" on:submit|preventDefault={create}>
        <label>Name <input class="input" bind:value={name} placeholder="e.g. Default status" /></label>
        <label>
          When
          <select class="input" bind:value={event}>
            <option value="entry.created">an entry is created</option>
            <option value="entry.updated">an entry is updated</option>
          </select>
        </label>
        {#if event === "entry.updated"}
          <label>
            Only when this changes
            <select class="input" bind:value={watch}>
              <option value="">any property</option>
              <option value={TITLE_KEY}>Name</option>
              {#each properties as p (p.id)}<option value={p.id}>{p.name}</option>{/each}
            </select>
          </label>
        {/if}
        <fieldset>
          <legend>If (optional)</legend>
          <select class="input" bind:value={condProp}>
            <option value="">always</option>
            <option value={TITLE_KEY}>Name</option>
            {#each properties as p (p.id)}<option value={p.id}>{p.name}</option>{/each}
          </select>
          {#if condProp}
            <select class="input" bind:value={condOp}>{#each FILTER_OPS as op}<option value={op}>{op.replace("_", " ")}</option>{/each}</select>
            <input class="input" bind:value={condValue} placeholder="value (option name, number…)" />
          {/if}
        </fieldset>
        <fieldset>
          <legend>Then</legend>
          <select class="input" bind:value={actionType}>
            <option value="set_property">Set a property</option>
            <option value="create_page">Create a page</option>
            <option value="send_email">Email a member</option>
          </select>
          {#if actionType === "set_property"}
            <select class="input" bind:value={actionProp} required>
              <option value="" disabled>Property…</option>
              {#each properties as p (p.id)}<option value={p.id}>{p.name}</option>{/each}
            </select>
            <input class="input" bind:value={actionValue} placeholder="value (option name, number, true/false…)" />
          {:else if actionType === "create_page"}
            <input class="input" bind:value={pageTitle} placeholder={"Title, e.g. Follow-up: {{title}}"} />
          {:else}
            <select class="input" bind:value={emailUser} required>
              <option value="" disabled>Member…</option>
              {#each members as m (m.userId)}<option value={m.userId}>{m.name ?? m.email}</option>{/each}
            </select>
            <input class="input" bind:value={emailSubject} placeholder="Subject" />
          {/if}
          <p class="faint small">Use {"{{title}}"} or {"{{Property name}}"} in text.</p>
        </fieldset>
        <div class="row">
          <button class="btn btn-primary btn-sm">Create automation</button>
          <button class="btn btn-sm" type="button" on:click={() => (creating = false)}>Cancel</button>
        </div>
      </form>
    {:else}
      <button class="btn btn-sm" on:click={() => (creating = true)}>+ New automation</button>
    {/if}
  {/if}
</aside>

<style>
  .panel {
    position: fixed;
    top: 0;
    right: 0;
    bottom: 0;
    width: min(400px, 100vw);
    background: var(--bg);
    box-shadow: var(--shadow);
    z-index: 45;
    padding: 12px 16px;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  header,
  .row {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 8px;
  }
  h2 {
    font-size: 16px;
    margin: 0;
  }
  .small {
    font-size: 13px;
  }
  .automation {
    border: 1px solid var(--border);
    border-radius: var(--radius);
    padding: 8px 10px;
    display: grid;
    gap: 4px;
  }
  .automation.off {
    opacity: 0.6;
  }
  .actions,
  .runs {
    margin: 0;
    padding-left: 18px;
  }
  .runs .err {
    color: var(--danger);
  }
  .switch {
    font-size: 12px;
    display: inline-flex;
    gap: 4px;
    align-items: center;
  }
  .form {
    display: grid;
    gap: 8px;
  }
  .form label {
    display: grid;
    gap: 2px;
    font-size: 13px;
    color: var(--text-soft);
  }
  fieldset {
    border: 1px solid var(--border);
    border-radius: var(--radius);
    display: grid;
    gap: 6px;
    padding: 8px;
  }
  legend {
    font-size: 12px;
    color: var(--text-soft);
  }
</style>
