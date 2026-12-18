<script lang="ts">
  import { onDestroy, onMount } from "svelte";
  import { goto, invalidateAll } from "$app/navigation";
  import { page } from "$app/stores";
  import { canEdit, workspaceDocId, type ServerMessage } from "@leyra/shared";
  import { pagesApi, databasesApi, type Template } from "$lib/api";
  import { createTransport } from "$lib/editor/y-transport";
  import { logout, session } from "$lib/stores/session";
  import { workspaceState, buildTree } from "$lib/components/workspace";
  import PageTree from "$lib/components/PageTree.svelte";
  import SearchModal from "$lib/components/SearchModal.svelte";
  import TemplatePicker from "$lib/components/TemplatePicker.svelte";
  import { toast } from "$lib/components/toast";
  import { keymap, matchKey, shortcutLabel } from "$lib/editor/keymap";
  import type { LayoutData } from "./$types";

  export let data: LayoutData;

  let searchOpen = false;
  let templatesFor: { parentId: string | null } | null = null;
  let switcherOpen = false;
  let sidebarOpen = true;
  let expanded: Record<string, boolean> = {};

  $: workspace = data.workspace;
  $: pages = data.tree.pages;
  $: databases = data.tree.databases;
  $: editable = canEdit(data.tree.role);
  $: tree = buildTree(pages);
  $: activePageId = ($page.params as Record<string, string>).pageId ?? null;
  $: activeDbId = ($page.params as Record<string, string>).dbId ?? null;
  $: workspaceState.set({ workspace, pages, databases, offline: data.offline });

  // Expand ancestors of the active page so it's visible in the tree.
  $: if (activePageId) {
    const byId = new Map(pages.map((p) => [p.id, p]));
    let parent = byId.get(activePageId)?.parentId;
    const next = { ...expanded };
    let changed = false;
    while (parent) {
      if (!next[parent]) {
        next[parent] = true;
        changed = true;
      }
      parent = byId.get(parent)?.parentId ?? null;
    }
    if (changed) expanded = next;
  }

  // Live sidebar: the workspace room announces page/database changes from other members.
  let transport = createTransport({ docId: workspaceDocId(data.workspace.id) });
  let refreshTimer: ReturnType<typeof setTimeout> | null = null;
  const onRoomMessage = (msg: ServerMessage) => {
    if (msg.type !== "doc_changed") return;
    if (refreshTimer) clearTimeout(refreshTimer);
    refreshTimer = setTimeout(() => void invalidateAll(), 200);
  };

  onMount(() => {
    localStorage.setItem("leyra:lastWorkspace", data.workspace.id);
    transport.connect(onRoomMessage);
    try {
      expanded = JSON.parse(localStorage.getItem(`leyra:tree:${data.workspace.id}`) ?? "{}");
    } catch {
      expanded = {};
    }
  });
  $: if (typeof localStorage !== "undefined") localStorage.setItem(`leyra:tree:${workspace.id}`, JSON.stringify(expanded));

  // Reconnect the room when navigating between workspaces.
  let roomFor = data.workspace.id;
  $: if (workspace.id !== roomFor) {
    roomFor = workspace.id;
    transport.disconnect();
    transport = createTransport({ docId: workspaceDocId(workspace.id) });
    transport.connect(onRoomMessage);
    localStorage.setItem("leyra:lastWorkspace", workspace.id);
  }

  onDestroy(() => {
    transport.disconnect();
    if (refreshTimer) clearTimeout(refreshTimer);
  });

  const createPage = async (parentId: string | null = null, templateId?: string) => {
    try {
      const created = await pagesApi.create({ workspaceId: workspace.id, parentId, templateId });
      await invalidateAll();
      await goto(`/w/${workspace.id}/p/${created.id}`);
    } catch (err) {
      toast.error((err as Error).message);
    }
  };

  const pickTemplate = (template: Template) => {
    const parentId = templatesFor?.parentId ?? null;
    templatesFor = null;
    void createPage(parentId, template.id);
  };

  const createDatabase = async () => {
    const name = prompt("Database name", "Untitled database");
    if (name === null) return;
    try {
      const db = await databasesApi.create(workspace.id, name);
      await invalidateAll();
      await goto(`/w/${workspace.id}/db/${db.id}`);
    } catch (err) {
      toast.error((err as Error).message);
    }
  };

  const archivePage = async (pageId: string) => {
    try {
      await pagesApi.archive(pageId);
      toast.info("Moved to trash");
      await invalidateAll();
      if (activePageId === pageId) await goto(`/w/${workspace.id}`);
    } catch (err) {
      toast.error((err as Error).message);
    }
  };

  const onKey = (e: KeyboardEvent) => {
    const target = e.target as HTMLElement;
    const inEditorSelection = target.closest?.(".block-text") && !window.getSelection()?.isCollapsed;
    if (matchKey(e, keymap.search) && !inEditorSelection) {
      e.preventDefault();
      searchOpen = true;
    }
  };

  const signOut = async () => {
    await logout();
    await goto("/login");
  };
</script>

<svelte:window on:keydown={onKey} />
<svelte:head><title>{workspace.name} · Leyra</title></svelte:head>

<div class="shell" class:collapsed={!sidebarOpen}>
  <aside class="sidebar" aria-label="Workspace navigation">
    <div class="switcher">
      <button class="ws-button" on:click={() => (switcherOpen = !switcherOpen)} aria-expanded={switcherOpen}>
        <span class="badge">{workspace.name.slice(0, 1).toUpperCase()}</span>
        <span class="ws-name">{workspace.name}</span>
        <span class="faint">⌄</span>
      </button>
      <button class="collapse" aria-label="Collapse sidebar" title="Collapse sidebar" on:click={() => (sidebarOpen = false)}>«</button>
      {#if switcherOpen}
        <div class="popover switch-menu">
          <div class="menu-label">{$session.user?.email}</div>
          {#each data.workspaces as ws (ws.id)}
            <a class="menu-item" href="/w/{ws.id}" on:click={() => (switcherOpen = false)}>{ws.name}{#if ws.id === workspace.id}<span class="faint"> ✓</span>{/if}</a>
          {/each}
          <a class="menu-item" href="/?choose=1">+ Create or join workspace</a>
          <button class="menu-item" on:click={signOut}>Sign out</button>
        </div>
      {/if}
    </div>

    <nav class="nav">
      <button class="nav-item" on:click={() => (searchOpen = true)}>🔍 Search <span class="kbd">{shortcutLabel(keymap.search)}</span></button>
      <a class="nav-item" href="/w/{workspace.id}" class:active={!activePageId && !activeDbId && $page.url.pathname === `/w/${workspace.id}`}>🏠 Home</a>
      <a class="nav-item" href="/w/{workspace.id}/settings" class:active={$page.url.pathname.endsWith("/settings")}>⚙️ Settings &amp; members</a>
    </nav>

    {#if data.offline}<div class="offline-note">Offline — showing cached workspace</div>{/if}

    <section class="section">
      <header class="section-head">
        <span>Pages</span>
        {#if editable}
          <span class="section-actions">
            <button class="mini" title="New page from template" aria-label="New page from template" on:click={() => (templatesFor = { parentId: null })}>☰</button>
            <button class="mini" title="New page" aria-label="New page" on:click={() => createPage(null)}>+</button>
          </span>
        {/if}
      </header>
      <PageTree nodes={tree} workspaceId={workspace.id} activeId={activePageId} canEdit={editable} bind:expanded onAddChild={(id) => createPage(id)} onArchive={archivePage} />
      {#if pages.length === 0}<p class="faint empty">No pages yet</p>{/if}
    </section>

    <section class="section">
      <header class="section-head">
        <span>Databases</span>
        {#if editable}<button class="mini" title="New database" aria-label="New database" on:click={createDatabase}>+</button>{/if}
      </header>
      <ul class="db-list">
        {#each databases as db (db.id)}
          <li><a class="nav-item" class:active={activeDbId === db.id} href="/w/{workspace.id}/db/{db.id}">{db.icon ?? "▦"} {db.name}</a></li>
        {/each}
      </ul>
    </section>

    <div class="bottom">
      <a class="nav-item" href="/w/{workspace.id}/trash" class:active={$page.url.pathname.endsWith("/trash")}>🗑 Trash</a>
    </div>
  </aside>

  <div class="main">
    {#if !sidebarOpen}
      <button class="expand" aria-label="Show sidebar" title="Show sidebar" on:click={() => (sidebarOpen = true)}>☰</button>
    {/if}
    <slot />
  </div>
</div>

{#if searchOpen}
  <SearchModal workspaceId={workspace.id} {pages} onClose={() => (searchOpen = false)} />
{/if}
{#if templatesFor}
  <TemplatePicker workspaceId={workspace.id} canEdit={editable} onPick={pickTemplate} onClose={() => (templatesFor = null)} />
{/if}

<style>
  .shell {
    display: grid;
    grid-template-columns: 248px 1fr;
    min-height: 100vh;
  }
  .shell.collapsed {
    grid-template-columns: 0 1fr;
  }
  .collapsed .sidebar {
    visibility: hidden;
  }
  .sidebar {
    background: var(--sidebar);
    border-right: 1px solid var(--border);
    position: sticky;
    top: 0;
    height: 100vh;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    padding: 6px 6px 10px;
    gap: 6px;
  }
  .switcher {
    position: relative;
    display: flex;
    align-items: center;
  }
  .ws-button {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 8px;
    border: none;
    background: transparent;
    padding: 6px 8px;
    border-radius: 4px;
    text-align: left;
  }
  .ws-button:hover {
    background: var(--bg-hover);
  }
  .ws-name {
    flex: 1;
    font-weight: 600;
    font-size: 14px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .badge {
    width: 22px;
    height: 22px;
    border-radius: 5px;
    background: var(--text);
    color: var(--bg);
    font-size: 12px;
    font-weight: 700;
    display: grid;
    place-items: center;
  }
  .collapse,
  .expand,
  .mini {
    border: none;
    background: transparent;
    color: var(--text-faint);
    border-radius: 4px;
    width: 24px;
    height: 24px;
    padding: 0;
  }
  .collapse:hover,
  .mini:hover,
  .expand:hover {
    background: var(--bg-active);
  }
  .expand {
    position: fixed;
    top: 10px;
    left: 10px;
    z-index: 20;
  }
  .switch-menu {
    top: 38px;
    left: 4px;
    width: 240px;
  }
  .switch-menu a {
    text-decoration: none;
  }
  .nav,
  .db-list {
    display: flex;
    flex-direction: column;
    gap: 1px;
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .nav-item {
    display: flex;
    align-items: center;
    gap: 6px;
    width: 100%;
    border: none;
    background: transparent;
    border-radius: 4px;
    padding: 4px 8px;
    font-size: 14px;
    color: var(--text-soft);
    text-decoration: none;
    text-align: left;
    min-height: 28px;
  }
  .nav-item:hover {
    background: var(--bg-hover);
  }
  .nav-item.active {
    background: var(--bg-active);
    color: var(--text);
  }
  .kbd {
    margin-left: auto;
    font-size: 11px;
    color: var(--text-faint);
  }
  .section {
    margin-top: 8px;
  }
  .section-head {
    display: flex;
    justify-content: space-between;
    align-items: center;
    font-size: 12px;
    font-weight: 600;
    color: var(--text-faint);
    padding: 2px 8px;
  }
  .section-actions {
    display: inline-flex;
  }
  .empty {
    font-size: 13px;
    padding: 2px 10px;
    margin: 0;
  }
  .bottom {
    margin-top: auto;
  }
  .offline-note {
    font-size: 12px;
    background: #fdecc8;
    color: #6b4b00;
    border-radius: 4px;
    padding: 4px 8px;
  }
  .main {
    min-width: 0;
    position: relative;
  }
  @media (max-width: 800px) {
    .shell {
      grid-template-columns: 1fr;
    }
    .sidebar {
      position: fixed;
      z-index: 30;
      width: 260px;
      box-shadow: var(--shadow);
    }
    .shell.collapsed .sidebar {
      display: none;
    }
  }
</style>
