<script lang="ts">
  import { onMount } from "svelte";
  import { goto } from "$app/navigation";
  import { restoreSession, session, logout } from "$lib/stores/session";
  import { workspacesApi, type Workspace } from "$lib/api";
  import { toast } from "$lib/components/toast";

  let workspaces: Workspace[] = [];
  let loading = true;
  let name = "";
  let creating = false;

  onMount(async () => {
    const state = await restoreSession();
    if (state.status !== "authenticated") {
      await goto("/login");
      return;
    }
    workspaces = await workspacesApi.list().catch(() => []);
    loading = false;
    const last = localStorage.getItem("leyra:lastWorkspace");
    const target = workspaces.find((w) => w.id === last) ?? (workspaces.length === 1 ? workspaces[0] : undefined);
    if (target && !new URLSearchParams(location.search).has("choose")) await goto(`/w/${target.id}`, { replaceState: true });
  });

  const create = async () => {
    if (!name.trim()) return;
    creating = true;
    try {
      const ws = await workspacesApi.create(name.trim());
      await goto(`/w/${ws.id}/p/${ws.defaultPageId}`);
    } catch (err) {
      toast.error((err as Error).message);
    } finally {
      creating = false;
    }
  };
</script>

<svelte:head><title>Leyra</title></svelte:head>

<main class="home">
  <div class="panel">
    <h1>Leyra</h1>
    {#if loading}
      <p class="faint">Loading…</p>
    {:else}
      <p class="muted">Signed in as {$session.user?.email}. <button class="link" on:click={async () => { await logout(); await goto("/login"); }}>Sign out</button></p>
      {#if workspaces.length > 0}
        <h2>Your workspaces</h2>
        <ul class="list">
          {#each workspaces as ws (ws.id)}
            <li>
              <a href="/w/{ws.id}" class="ws">
                <span class="badge">{ws.name.slice(0, 1).toUpperCase()}</span>
                <span class="ws-name">{ws.name}</span>
                <span class="faint">{ws.role} · {ws.memberCount ?? 1} member{ws.memberCount === 1 ? "" : "s"}</span>
              </a>
            </li>
          {/each}
        </ul>
      {/if}
      <h2>{workspaces.length ? "Create another workspace" : "Create your first workspace"}</h2>
      <form class="create" on:submit|preventDefault={create}>
        <input class="input" placeholder="Workspace name" bind:value={name} aria-label="Workspace name" />
        <button class="btn btn-primary" disabled={creating || !name.trim()}>Create</button>
      </form>
    {/if}
  </div>
</main>

<style>
  .home {
    min-height: 100vh;
    display: grid;
    place-items: center;
    padding: 24px;
    background: var(--bg-soft);
  }
  .panel {
    width: min(520px, 100%);
    background: var(--bg);
    border-radius: 12px;
    box-shadow: var(--shadow);
    padding: 28px 32px;
  }
  h1 {
    margin: 0 0 4px;
  }
  h2 {
    font-size: 14px;
    color: var(--text-soft);
    font-weight: 600;
    margin: 20px 0 8px;
  }
  .list {
    list-style: none;
    padding: 0;
    margin: 0;
    display: grid;
    gap: 4px;
  }
  .ws {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 8px;
    border-radius: var(--radius);
    text-decoration: none;
  }
  .ws:hover {
    background: var(--bg-hover);
  }
  .ws-name {
    flex: 1;
    font-weight: 500;
  }
  .badge {
    width: 28px;
    height: 28px;
    border-radius: 6px;
    background: var(--text);
    color: var(--bg);
    display: grid;
    place-items: center;
    font-weight: 700;
  }
  .create {
    display: flex;
    gap: 8px;
  }
  .link {
    border: none;
    background: none;
    color: var(--accent);
    padding: 0;
  }
</style>
