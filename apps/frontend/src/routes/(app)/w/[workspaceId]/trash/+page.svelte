<script lang="ts">
  import { onMount } from "svelte";
  import { invalidateAll } from "$app/navigation";
  import { pagesApi, workspacesApi, type PageSummary } from "$lib/api";
  import { toast } from "$lib/components/toast";
  import type { PageData } from "./$types";

  export let data: PageData;
  let items: PageSummary[] = [];
  let loading = true;

  const load = async () => {
    items = await workspacesApi.trash(data.workspace.id).catch(() => []);
    loading = false;
  };
  onMount(load);

  const restore = async (p: PageSummary) => {
    await pagesApi.restore(p.id).catch((err) => toast.error(err.message));
    toast.success(`Restored “${p.title}”`);
    await Promise.all([load(), invalidateAll()]);
  };

  const destroy = async (p: PageSummary) => {
    if (!confirm(`Permanently delete “${p.title}” and its subpages? This cannot be undone.`)) return;
    await pagesApi.destroy(p.id).catch((err) => toast.error(err.message));
    await load();
  };
</script>

<div class="trash">
  <h1>Trash</h1>
  <p class="muted">Pages moved to the trash, including their subpages.</p>
  {#if loading}
    <p class="faint">Loading…</p>
  {:else}
    <ul>
      {#each items as p (p.id)}
        <li>
          <span class="name">{p.icon ?? "📄"} {p.title || "Untitled"}</span>
          <span class="faint">deleted {p.archivedAt ? new Date(p.archivedAt).toLocaleString() : ""}</span>
          <button class="btn btn-sm" on:click={() => restore(p)}>Restore</button>
          <button class="btn btn-sm btn-danger" on:click={() => destroy(p)}>Delete forever</button>
        </li>
      {:else}
        <li class="faint">Trash is empty.</li>
      {/each}
    </ul>
  {/if}
</div>

<style>
  .trash {
    max-width: 760px;
    margin: 0 auto;
    padding: 56px 48px;
  }
  ul {
    list-style: none;
    padding: 0;
  }
  li {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 8px 0;
    border-bottom: 1px solid var(--border);
  }
  .name {
    flex: 1;
    font-weight: 500;
  }
</style>
