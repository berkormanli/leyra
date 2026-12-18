<script lang="ts">
  import { invalidateAll, goto } from "$app/navigation";
  import { canEdit, hasRole, type AwarenessState } from "@leyra/shared";
  import Editor from "$lib/editor/Editor.svelte";
  import Presence from "$lib/components/Presence.svelte";
  import { workspaceState, ancestors } from "$lib/components/workspace";
  import { pagesApi, workspacesApi, api, type PageVersion } from "$lib/api";
  import { toast } from "$lib/components/toast";
  import type { ConnectionStatus } from "$lib/editor/y-transport";
  import type { PageData } from "./$types";

  export let data: PageData;

  /** New pages are stored as "Untitled"; show that as a placeholder instead of real text. */
  const displayTitle = (t: string) => (t === "Untitled" ? "" : t);
  let title = displayTitle(data.page.title);
  let icon = data.page.icon;
  let status: ConnectionStatus = "connecting";
  let peers: AwarenessState[] = [];
  let menuOpen = false;
  let historyOpen = false;
  let versions: PageVersion[] = [];
  let preview: { id: string; plaintext: string } | null = null;
  let shareOpen = false;
  let shareEmail = "";
  let shareRole = "editor";
  let grants: Array<{ userId: string; role: string; email?: string; name?: string | null }> = [];
  let titleTimer: ReturnType<typeof setTimeout> | null = null;
  let lastPageId = data.page.id;

  $: pageId = data.page.id;
  $: editable = canEdit(data.page.role);
  $: isAdmin = hasRole(data.page.role, "admin");
  $: crumbs = ancestors($workspaceState.pages, pageId).slice(0, -1);
  $: if (pageId !== lastPageId) {
    lastPageId = pageId;
    title = displayTitle(data.page.title);
    icon = data.page.icon;
    historyOpen = false;
    shareOpen = false;
  }

  const setStatus = (s: ConnectionStatus) => (status = s);
  const setPeers = (p: AwarenessState[]) => (peers = p);

  const closeMenu = (e: MouseEvent) => {
    if (!(e.target instanceof Element && e.target.closest(".page-menu, .menu-trigger"))) menuOpen = false;
  };

  const saveTitle = () => {
    if (titleTimer) clearTimeout(titleTimer);
    titleTimer = setTimeout(async () => {
      try {
        await pagesApi.update(pageId, { title });
        await invalidateAll();
      } catch (err) {
        toast.error((err as Error).message);
      }
    }, 400);
  };

  const onTitleKey = (e: KeyboardEvent) => {
    if (e.key === "Enter") {
      e.preventDefault();
      (document.querySelector(".editor .block-text") as HTMLElement | null)?.focus();
    }
  };

  const ICONS = ["📄", "📝", "📌", "🎯", "🚀", "💡", "📚", "🗓️", "✅", "🛠️", "🎨", "📈"];
  const setIcon = async () => {
    const choice = prompt(`Page icon (emoji). Suggestions: ${ICONS.join(" ")}`, icon ?? "📄");
    if (choice === null) return;
    icon = choice.trim().slice(0, 8) || null;
    await pagesApi.update(pageId, { icon }).catch((err) => toast.error(err.message));
    await invalidateAll();
  };

  /** Another member renamed the page: refresh meta without touching the editor. */
  const onMetaChanged = async () => {
    const fresh = await pagesApi.get(pageId).catch(() => null);
    if (fresh && document.activeElement?.classList.contains("title") !== true) {
      title = displayTitle(fresh.title);
      icon = fresh.icon;
    }
    await invalidateAll();
  };

  const exportMarkdown = async () => {
    menuOpen = false;
    const res = await api.request<Response>(`/api/v1/pages/${pageId}/export`, { raw: true });
    if (!res.ok) return toast.error("Export failed");
    const blob = await res.blob();
    const a = document.createElement("a");
    a.href = URL.createObjectURL(blob);
    a.download = `${title || "page"}.md`;
    a.click();
    URL.revokeObjectURL(a.href);
  };

  const openHistory = async () => {
    menuOpen = false;
    historyOpen = true;
    versions = await pagesApi.versions(pageId).catch(() => []);
  };

  const saveVersion = async () => {
    const label = prompt("Name this version (optional)") ?? undefined;
    await pagesApi.saveVersion(pageId, label || undefined).catch((err) => toast.error(err.message));
    versions = await pagesApi.versions(pageId).catch(() => versions);
  };

  const showVersion = async (v: PageVersion) => {
    const detail = await pagesApi.version(pageId, v.id);
    preview = { id: v.id, plaintext: detail.plaintext };
  };

  const restore = async (versionId: string) => {
    if (!confirm("Restore this version? Current content will be replaced (you can restore it again from history).")) return;
    await pagesApi.restoreVersion(pageId, versionId).catch((err) => toast.error(err.message));
    toast.success("Version restored");
    preview = null;
    historyOpen = false;
  };

  const saveTemplate = async () => {
    menuOpen = false;
    const name = prompt("Template name", title || "Untitled");
    if (!name) return;
    await workspacesApi
      .saveTemplate(data.page.workspaceId, pageId, name)
      .then(() => toast.success("Saved as template"))
      .catch((err) => toast.error(err.message));
  };

  const openShare = async () => {
    menuOpen = false;
    shareOpen = true;
    grants = await api.get<typeof grants>(`/api/v1/pages/${pageId}/permissions`).catch(() => []);
  };

  const share = async () => {
    if (!shareEmail.trim()) return;
    try {
      await api.post(`/api/v1/pages/${pageId}/permissions`, { email: shareEmail.trim(), role: shareRole });
      shareEmail = "";
      grants = await api.get(`/api/v1/pages/${pageId}/permissions`);
      toast.success("Access granted");
    } catch (err) {
      toast.error((err as Error).message);
    }
  };

  const revoke = async (userId: string) => {
    await api.del(`/api/v1/pages/${pageId}/permissions/${userId}`).catch((err) => toast.error(err.message));
    grants = grants.filter((g) => g.userId !== userId);
  };

  const revisionLabel = (revision: string) => (/^\d+$/.test(revision) ? `rev ${revision}` : revision);

  const trash = async () => {
    menuOpen = false;
    await pagesApi.archive(pageId).catch((err) => toast.error(err.message));
    toast.info("Moved to trash");
    await invalidateAll();
    await goto(`/w/${data.page.workspaceId}`);
  };
</script>

<svelte:head><title>{title || "Untitled"} · Leyra</title></svelte:head>
<svelte:window on:click={closeMenu} />

<header class="topbar">
  <nav class="crumbs" aria-label="Breadcrumbs">
    {#each crumbs as c (c.id)}
      <a href="/w/{c.workspaceId}/p/{c.id}">{c.icon ?? ""} {c.title || "Untitled"}</a><span class="sep">/</span>
    {/each}
    <span class="current">{icon ?? ""} {title || "Untitled"}</span>
    {#if data.page.archivedAt}<span class="tag">In trash</span>{/if}
    {#if !editable}<span class="tag">View only</span>{/if}
  </nav>
  <div class="actions">
    <Presence {peers} {status} />
    {#if isAdmin}<button class="btn btn-sm btn-ghost" on:click={openShare}>Share</button>{/if}
    <button class="btn btn-sm btn-ghost menu-trigger" aria-label="Page menu" on:click={() => (menuOpen = !menuOpen)}>•••</button>
    {#if menuOpen}
      <div class="popover page-menu">
        <button class="menu-item" on:click={openHistory}>🕘 Page history</button>
        <button class="menu-item" on:click={exportMarkdown}>⬇ Export as Markdown</button>
        {#if editable}<button class="menu-item" on:click={saveTemplate}>☰ Save as template</button>{/if}
        {#if editable}<button class="menu-item danger" on:click={trash}>🗑 Move to trash</button>{/if}
      </div>
    {/if}
  </div>
</header>

<article class="page">
  <div class="page-head">
    {#if editable}
      <button class="icon" on:click={setIcon} aria-label="Change icon">{icon ?? "📄"}</button>
    {:else if icon}
      <span class="icon">{icon}</span>
    {/if}
    <!-- svelte-ignore a11y-autofocus -->
    <input
      class="title"
      bind:value={title}
      placeholder="Untitled"
      readonly={!editable}
      aria-label="Page title"
      autofocus={data.page.title === "Untitled"}
      on:input={saveTitle}
      on:keydown={onTitleKey}
    />
  </div>
  {#key pageId}
    <Editor
      docId={pageId}
      workspaceId={data.page.workspaceId}
      readOnly={!editable || Boolean(data.page.archivedAt)}
      onStatus={setStatus}
      onPeers={setPeers}
      {onMetaChanged}
    />
  {/key}
</article>

{#if historyOpen}
  <aside class="panel" aria-label="Page history">
    <header>
      <h2>Page history</h2>
      <button class="btn btn-sm btn-ghost" aria-label="Close" on:click={() => ((historyOpen = false), (preview = null))}>✕</button>
    </header>
    {#if editable}<button class="btn btn-sm" on:click={saveVersion}>Save current version</button>{/if}
    <ul class="versions">
      {#each versions as v (v.id)}
        <li class:active={preview?.id === v.id}>
          <button class="menu-item" on:click={() => showVersion(v)}>
            <span>{new Date(v.createdAt).toLocaleString()}</span>
            <span class="faint">{revisionLabel(v.revision)}</span>
          </button>
        </li>
      {:else}
        <li class="faint">No versions yet. Versions are recorded automatically while you edit.</li>
      {/each}
    </ul>
    {#if preview}
      <div class="preview">
        <pre>{preview.plaintext || "(empty)"}</pre>
        {#if editable}<button class="btn btn-primary btn-sm" on:click={() => preview && restore(preview.id)}>Restore this version</button>{/if}
      </div>
    {/if}
  </aside>
{/if}

{#if shareOpen}
  <aside class="panel" aria-label="Share page">
    <header>
      <h2>Share “{title || "Untitled"}”</h2>
      <button class="btn btn-sm btn-ghost" aria-label="Close" on:click={() => (shareOpen = false)}>✕</button>
    </header>
    <p class="faint">Give someone access to this page and its subpages without adding them to the workspace.</p>
    <form class="share-form" on:submit|preventDefault={share}>
      <input class="input" type="email" placeholder="Email" bind:value={shareEmail} aria-label="Email to share with" />
      <select class="input" bind:value={shareRole} aria-label="Role">
        <option value="viewer">Can view</option>
        <option value="editor">Can edit</option>
        <option value="admin">Full access</option>
      </select>
      <button class="btn btn-primary">Invite</button>
    </form>
    <ul class="versions">
      {#each grants as g (g.userId)}
        <li class="grant"><span class="grantee">{g.name ?? g.email ?? g.userId}</span><span class="tag">{g.role}</span><button class="btn btn-sm btn-ghost" on:click={() => revoke(g.userId)}>Remove</button></li>
      {/each}
    </ul>
  </aside>
{/if}

<style>
  .topbar {
    position: sticky;
    top: 0;
    z-index: 10;
    display: flex;
    justify-content: space-between;
    align-items: center;
    padding: 6px 12px 6px 16px;
    background: var(--bg);
    min-height: 44px;
  }
  .crumbs {
    display: flex;
    align-items: center;
    gap: 4px;
    font-size: 14px;
    min-width: 0;
    overflow: hidden;
    white-space: nowrap;
  }
  .crumbs a {
    color: var(--text-soft);
    text-decoration: none;
    padding: 2px 4px;
    border-radius: 4px;
  }
  .crumbs a:hover {
    background: var(--bg-hover);
  }
  .sep {
    color: var(--text-faint);
  }
  .current {
    padding: 2px 4px;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .actions {
    position: relative;
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .page-menu {
    right: 0;
    top: 34px;
    width: 220px;
  }
  .page {
    max-width: 760px;
    margin: 0 auto;
    padding: 48px 72px 120px;
  }
  .page-head {
    margin-bottom: 8px;
  }
  .icon {
    font-size: 56px;
    line-height: 1;
    border: none;
    background: transparent;
    padding: 4px;
    border-radius: 6px;
    display: inline-block;
    margin-bottom: 8px;
  }
  button.icon:hover {
    background: var(--bg-hover);
  }
  .title {
    display: block;
    width: 100%;
    border: none;
    outline: none;
    background: transparent;
    font-size: 40px;
    font-weight: 700;
    line-height: 1.2;
    padding: 0;
    margin-bottom: 12px;
  }
  .title::placeholder {
    color: var(--text-faint);
  }
  .panel {
    position: fixed;
    top: 0;
    right: 0;
    bottom: 0;
    width: min(380px, 100vw);
    background: var(--bg);
    box-shadow: var(--shadow);
    z-index: 40;
    padding: 12px 16px;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .panel header {
    display: flex;
    justify-content: space-between;
    align-items: center;
  }
  .panel h2 {
    font-size: 16px;
    margin: 0;
  }
  .versions {
    list-style: none;
    padding: 0;
    margin: 0;
    font-size: 13px;
  }
  .versions li.active {
    background: var(--bg-active);
    border-radius: 4px;
  }
  .versions .menu-item {
    justify-content: space-between;
  }
  .preview pre {
    white-space: pre-wrap;
    background: var(--bg-soft);
    border-radius: var(--radius);
    padding: 10px;
    font-size: 13px;
    max-height: 40vh;
    overflow: auto;
  }
  .share-form {
    display: flex;
    gap: 6px;
  }
  .share-form .input {
    width: auto;
    flex: 1;
  }
  .grant {
    display: flex;
    gap: 8px;
    align-items: center;
    padding: 4px 0;
  }
  @media (max-width: 800px) {
    .page {
      padding: 32px 28px 120px;
    }
    .title {
      font-size: 30px;
    }
  }
</style>
