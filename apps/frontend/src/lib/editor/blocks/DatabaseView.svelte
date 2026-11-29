<script lang="ts">
  import { onMount } from "svelte";
  import { databasesApi, type Database } from "$lib/api";
  import DatabaseSurface from "$lib/database/DatabaseSurface.svelte";
  import type { BlockProps } from "../schema";

  export let props: BlockProps = {};
  export let workspaceId = "";
  export let readOnly = false;
  export let onUpdate: (props: BlockProps) => void = () => {};

  let databases: Database[] = [];
  let name = "";
  let loaded = false;

  $: dbId = typeof props.dbId === "string" ? props.dbId : "";

  onMount(async () => {
    if (!dbId && workspaceId) {
      databases = await databasesApi.list(workspaceId).catch(() => []);
      loaded = true;
    }
  });

  const rememberView = (viewId: string) => {
    if (!readOnly) onUpdate({ dbId, viewId });
  };

  const create = async () => {
    const db = await databasesApi.create(workspaceId, name.trim() || "Untitled database");
    onUpdate({ dbId: db.id });
  };
</script>

<div class="db-block" contenteditable="false">
  {#if dbId}
    <div class="db-head">
      <a class="open" href="/w/{workspaceId}/db/{dbId}">Open as page ↗</a>
    </div>
    <DatabaseSurface {dbId} {workspaceId} inline initialViewId={typeof props.viewId === "string" ? props.viewId : undefined} onViewChange={rememberView} />
  {:else if !readOnly}
    <div class="picker">
      <div class="menu-label">Link a database</div>
      {#if loaded && databases.length === 0}<p class="faint">No databases yet.</p>{/if}
      {#each databases as db (db.id)}
        <button class="menu-item" on:click={() => onUpdate({ dbId: db.id })}>{db.icon ?? "▦"} {db.name}</button>
      {/each}
      <form class="create" on:submit|preventDefault={create}>
        <input class="input" placeholder="New database name" bind:value={name} aria-label="New database name" />
        <button class="btn" type="submit">Create</button>
      </form>
    </div>
  {:else}
    <p class="faint">Empty database block</p>
  {/if}
</div>

<style>
  .db-block {
    width: 100%;
    margin: 4px 0;
  }
  .db-head {
    display: flex;
    justify-content: flex-end;
  }
  .open {
    font-size: 12px;
    color: var(--text-soft);
    text-decoration: none;
  }
  .picker {
    background: var(--bg-soft);
    border-radius: var(--radius);
    padding: 8px;
  }
  .create {
    display: flex;
    gap: 6px;
    margin-top: 6px;
  }
</style>
