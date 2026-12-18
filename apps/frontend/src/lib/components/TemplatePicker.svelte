<script lang="ts">
  import { onMount } from "svelte";
  import { workspacesApi, type Template } from "$lib/api";
  import { toast } from "./toast";

  export let workspaceId: string;
  export let canEdit = false;
  export let onPick: (template: Template) => void;
  export let onClose: () => void;

  let templates: Template[] = [];
  let loading = true;

  onMount(async () => {
    templates = await workspacesApi.templates(workspaceId).catch(() => []);
    loading = false;
  });

  const remove = async (t: Template) => {
    if (!confirm(`Delete template "${t.name}"?`)) return;
    await workspacesApi.deleteTemplate(workspaceId, t.id).catch((err) => toast.error(err.message));
    templates = templates.filter((x) => x.id !== t.id);
  };
</script>

<div class="backdrop" role="presentation" on:click|self={onClose} on:keydown={(e) => e.key === "Escape" && onClose()}>
  <div class="modal" role="dialog" aria-modal="true" aria-label="Templates">
    <header>
      <h2>New page from template</h2>
      <button class="btn btn-ghost" on:click={onClose} aria-label="Close">✕</button>
    </header>
    {#if loading}
      <p class="faint">Loading templates…</p>
    {:else}
      <div class="grid">
        {#each templates as t (t.id)}
          <div class="card">
            <button class="pick" on:click={() => onPick(t)}>
              <span class="icon">{t.icon ?? "📄"}</span>
              <span class="name">{t.name}</span>
              <span class="desc">{t.description || `${t.blockCount} blocks`}</span>
            </button>
            {#if !t.builtin && canEdit}
              <button class="remove btn btn-sm btn-ghost" aria-label="Delete template {t.name}" on:click={() => remove(t)}>✕</button>
            {/if}
            {#if !t.builtin}<span class="tag custom">Workspace</span>{/if}
          </div>
        {/each}
      </div>
    {/if}
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    background: rgba(15, 15, 15, 0.45);
    z-index: 80;
    display: grid;
    place-items: center;
    padding: 16px;
  }
  .modal {
    width: min(720px, 100%);
    max-height: 80vh;
    overflow-y: auto;
    background: var(--bg);
    border-radius: 10px;
    box-shadow: var(--shadow);
    padding: 16px 20px 20px;
  }
  header {
    display: flex;
    justify-content: space-between;
    align-items: center;
  }
  h2 {
    font-size: 18px;
    margin: 0;
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(200px, 1fr));
    gap: 10px;
    margin-top: 12px;
  }
  .card {
    position: relative;
  }
  .pick {
    width: 100%;
    height: 100%;
    text-align: left;
    border: 1px solid var(--border);
    background: var(--bg);
    border-radius: var(--radius);
    padding: 12px;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .pick:hover {
    background: var(--bg-hover);
  }
  .icon {
    font-size: 24px;
  }
  .name {
    font-weight: 600;
  }
  .desc {
    font-size: 13px;
    color: var(--text-soft);
  }
  .remove {
    position: absolute;
    top: 4px;
    right: 4px;
  }
  .custom {
    position: absolute;
    bottom: 8px;
    right: 8px;
    font-size: 11px;
  }
</style>
