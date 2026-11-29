<script lang="ts">
  import { workspaceState } from "$lib/components/workspace";
  import { session } from "$lib/stores/session";

  $: recent = [...$workspaceState.pages].sort((a, b) => b.updatedAt.localeCompare(a.updatedAt)).slice(0, 8);
  $: hour = new Date().getHours();
  $: greeting = hour < 12 ? "Good morning" : hour < 18 ? "Good afternoon" : "Good evening";
</script>

<div class="home">
  <h1>{greeting}{$session.user?.name ? `, ${$session.user.name}` : ""}</h1>
  <h2>Recently edited</h2>
  <div class="grid">
    {#each recent as p (p.id)}
      <a class="card" href="/w/{p.workspaceId}/p/{p.id}">
        <span class="icon">{p.icon ?? "📄"}</span>
        <span class="title">{p.title || "Untitled"}</span>
        <span class="faint when">{new Date(p.updatedAt).toLocaleDateString()}</span>
      </a>
    {:else}
      <p class="faint">No pages yet — create one from the sidebar.</p>
    {/each}
  </div>
  {#if $workspaceState.databases.length}
    <h2>Databases</h2>
    <div class="grid">
      {#each $workspaceState.databases as db (db.id)}
        <a class="card" href="/w/{db.workspaceId}/db/{db.id}">
          <span class="icon">{db.icon ?? "▦"}</span>
          <span class="title">{db.name}</span>
        </a>
      {/each}
    </div>
  {/if}
</div>

<style>
  .home {
    max-width: 900px;
    margin: 0 auto;
    padding: 72px 48px;
  }
  h1 {
    font-size: 30px;
    margin: 0 0 32px;
  }
  h2 {
    font-size: 13px;
    color: var(--text-soft);
    font-weight: 600;
    margin: 24px 0 10px;
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(170px, 1fr));
    gap: 12px;
  }
  .card {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 14px;
    border-radius: 10px;
    background: var(--bg-soft);
    text-decoration: none;
    min-height: 110px;
  }
  .card:hover {
    background: var(--bg-active);
  }
  .icon {
    font-size: 24px;
  }
  .title {
    font-weight: 600;
    font-size: 14px;
  }
  .when {
    font-size: 12px;
    margin-top: auto;
  }
</style>
