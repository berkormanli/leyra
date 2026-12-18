<script lang="ts">
  import { invalidateAll, goto } from "$app/navigation";
  import { canEdit } from "@leyra/shared";
  import DatabaseSurface from "$lib/database/DatabaseSurface.svelte";
  import { databasesApi, type DatabaseDetail } from "$lib/api";
  import { toast } from "$lib/components/toast";
  import type { PageData } from "./$types";

  export let data: PageData;

  let detail: DatabaseDetail | null = null;
  let name = "";
  let timer: ReturnType<typeof setTimeout> | null = null;

  $: dbId = data.params.dbId;
  $: editable = canEdit(detail?.role);

  const onMeta = (d: DatabaseDetail) => {
    const first = !detail || detail.id !== d.id;
    detail = d;
    if (first || document.activeElement?.classList.contains("db-title") !== true) name = d.name;
  };

  const rename = () => {
    if (timer) clearTimeout(timer);
    timer = setTimeout(async () => {
      await databasesApi.update(dbId, { name }).catch((err) => toast.error(err.message));
      await invalidateAll();
    }, 400);
  };

  const onViewChange = (viewId: string) => {
    const url = new URL(window.location.href);
    url.searchParams.set("viewId", viewId);
    history.replaceState(history.state, "", url);
  };

  const remove = async () => {
    if (!detail || !confirm(`Delete database "${detail.name}" and all its entries? This cannot be undone.`)) return;
    await databasesApi.remove(dbId).catch((err) => toast.error(err.message));
    await invalidateAll();
    await goto(`/w/${data.params.workspaceId}`);
  };
</script>

<svelte:head><title>{name || "Database"} · Leyra</title></svelte:head>

<div class="db-page">
  <header class="head">
    <span class="icon">{detail?.icon ?? "▦"}</span>
    <input class="db-title" bind:value={name} placeholder="Untitled database" readonly={!editable} aria-label="Database name" on:input={rename} />
    {#if editable}<button class="btn btn-sm btn-ghost btn-danger" on:click={remove}>Delete database</button>{/if}
  </header>
  {#key dbId}
    <DatabaseSurface {dbId} workspaceId={data.params.workspaceId} initialViewId={data.viewId} initialEntryId={data.entryId} {onViewChange} {onMeta} />
  {/key}
</div>

<style>
  .db-page {
    padding: 48px 56px 80px;
    max-width: 1400px;
  }
  .head {
    display: flex;
    align-items: center;
    gap: 10px;
    margin-bottom: 16px;
  }
  .icon {
    font-size: 34px;
  }
  .db-title {
    flex: 1;
    border: none;
    outline: none;
    background: transparent;
    font-size: 34px;
    font-weight: 700;
  }
  @media (max-width: 800px) {
    .db-page {
      padding: 32px 16px;
    }
  }
</style>
