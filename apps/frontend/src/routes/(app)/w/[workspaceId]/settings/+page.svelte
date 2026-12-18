<script lang="ts">
  import { onMount } from "svelte";
  import { goto, invalidateAll } from "$app/navigation";
  import { hasRole, ROLES } from "@leyra/shared";
  import { authApi, filesApi, workspacesApi, type AuditEvent, type FileRecord, type Member } from "$lib/api";
  import { session } from "$lib/stores/session";
  import { toast } from "$lib/components/toast";
  import PluginsPanel from "$lib/components/PluginsPanel.svelte";
  import type { PageData } from "./$types";

  export let data: PageData;

  type Tab = "general" | "members" | "files" | "audit" | "plugins" | "account";
  let tab: Tab = "members";
  let members: Member[] = [];
  let files: FileRecord[] = [];
  let audit: AuditEvent[] = [];
  let inviteEmail = "";
  let inviteRole = "editor";
  let wsName = data.workspace.name;
  let profileName = $session.user?.name ?? "";
  let currentPassword = "";
  let newPassword = "";
  let uploading = false;
  let fileInput: HTMLInputElement;

  $: role = data.workspace.role;
  $: isAdmin = hasRole(role, "admin");
  $: isOwner = role === "owner";
  $: canUpload = hasRole(role, "editor");

  const loadTab = async (t: Tab) => {
    if (t === "members") members = await workspacesApi.members(data.workspace.id).catch(() => []);
    if (t === "files") files = await filesApi.list(data.workspace.id).catch(() => []);
    if (t === "audit" && isAdmin) audit = await workspacesApi.audit(data.workspace.id).catch(() => []);
  };
  $: void loadTab(tab);
  onMount(() => {
    const requested = new URLSearchParams(location.search).get("tab") as Tab | null;
    if (requested) tab = requested;
  });

  const invite = async () => {
    try {
      await workspacesApi.invite(data.workspace.id, inviteEmail.trim(), inviteRole);
      inviteEmail = "";
      toast.success("Member added — they can sign in with an email link.");
      await loadTab("members");
    } catch (err) {
      toast.error((err as Error).message);
    }
  };

  const changeRole = async (m: Member, next: string) => {
    try {
      await workspacesApi.changeRole(data.workspace.id, m.userId, next);
      await loadTab("members");
    } catch (err) {
      toast.error((err as Error).message);
      await loadTab("members");
    }
  };

  const removeMember = async (m: Member) => {
    const self = m.userId === $session.user?.id;
    if (!confirm(self ? "Leave this workspace?" : `Remove ${m.name ?? m.email}?`)) return;
    try {
      await workspacesApi.removeMember(data.workspace.id, m.userId);
      if (self) await goto("/?choose=1");
      else await loadTab("members");
    } catch (err) {
      toast.error((err as Error).message);
    }
  };

  const renameWorkspace = async () => {
    await workspacesApi.update(data.workspace.id, { name: wsName }).catch((err) => toast.error(err.message));
    toast.success("Workspace renamed");
    await invalidateAll();
  };

  const deleteWorkspace = async () => {
    const typed = prompt(`Type "${data.workspace.name}" to delete this workspace and everything in it.`);
    if (typed !== data.workspace.name) return;
    await workspacesApi.remove(data.workspace.id).catch((err) => toast.error(err.message));
    localStorage.removeItem("leyra:lastWorkspace");
    await goto("/?choose=1");
  };

  const upload = async (event: Event) => {
    const file = (event.target as HTMLInputElement).files?.[0];
    if (!file) return;
    uploading = true;
    try {
      await filesApi.upload(data.workspace.id, file);
      toast.success(`Uploaded ${file.name}`);
      await loadTab("files");
    } catch (err) {
      toast.error((err as Error).message);
    } finally {
      uploading = false;
      fileInput.value = "";
    }
  };

  const download = async (f: FileRecord) => {
    const signed = await filesApi.download(f.id).catch((err) => (toast.error(err.message), null));
    if (signed) window.open(signed.url, "_blank", "noopener");
  };

  const deleteFile = async (f: FileRecord) => {
    if (!confirm(`Delete ${f.name}?`)) return;
    await filesApi.remove(f.id).catch((err) => toast.error(err.message));
    await loadTab("files");
  };

  const saveProfile = async () => {
    try {
      const user = await authApi.updateMe({
        name: profileName || undefined,
        ...(newPassword ? { currentPassword, newPassword } : {})
      });
      session.update((s) => ({ ...s, user }));
      currentPassword = "";
      newPassword = "";
      toast.success("Account updated");
    } catch (err) {
      toast.error((err as Error).message);
    }
  };

  const size = (n: number) => (n < 1024 ? `${n} B` : n < 1024 ** 2 ? `${(n / 1024).toFixed(1)} KB` : `${(n / 1024 ** 2).toFixed(1)} MB`);
  const describe = (e: AuditEvent) => {
    const meta = e.metadata ?? {};
    const detail = (meta.title ?? meta.name ?? meta.email ?? meta.role ?? "") as string;
    return detail ? `${e.action} · ${detail}` : e.action;
  };
  const TABS: Array<{ id: Tab; label: string; admin?: boolean }> = [
    { id: "members", label: "Members" },
    { id: "general", label: "General" },
    { id: "files", label: "Files" },
    { id: "audit", label: "Audit log", admin: true },
    { id: "plugins", label: "Plugins", admin: true },
    { id: "account", label: "My account" }
  ];
</script>

<svelte:head><title>Settings · {data.workspace.name}</title></svelte:head>

<div class="settings">
  <h1>Settings</h1>
  <div class="tabs" role="tablist">
    {#each TABS.filter((t) => !t.admin || isAdmin) as t (t.id)}
      <button role="tab" aria-selected={tab === t.id} class:active={tab === t.id} on:click={() => (tab = t.id)}>{t.label}</button>
    {/each}
  </div>

  {#if tab === "members"}
    {#if isAdmin}
      <form class="row" on:submit|preventDefault={invite}>
        <input class="input" type="email" placeholder="name@company.com" bind:value={inviteEmail} required aria-label="Invite email" />
        <select class="input narrow" bind:value={inviteRole} aria-label="Role">
          {#each ROLES.filter((r) => r !== "owner" || isOwner) as r}<option value={r}>{r}</option>{/each}
        </select>
        <button class="btn btn-primary">Invite</button>
      </form>
    {/if}
    <table>
      <thead><tr><th>Member</th><th>Role</th><th /></tr></thead>
      <tbody>
        {#each members as m (m.userId)}
          <tr>
            <td>
              <div class="who">{m.name ?? m.email}{#if m.userId === $session.user?.id}<span class="faint"> (you)</span>{/if}</div>
              <div class="faint small">{m.email}</div>
            </td>
            <td>
              {#if isAdmin && m.userId !== $session.user?.id && (m.role !== "owner" || isOwner)}
                <select class="input narrow" value={m.role} on:change={(e) => changeRole(m, e.currentTarget.value)} aria-label="Role for {m.email}">
                  {#each ROLES.filter((r) => r !== "owner" || isOwner) as r}<option value={r}>{r}</option>{/each}
                </select>
              {:else}
                <span class="tag">{m.role}</span>
              {/if}
            </td>
            <td class="right">
              {#if m.userId === $session.user?.id}
                <button class="btn btn-sm" on:click={() => removeMember(m)}>Leave</button>
              {:else if isAdmin && (m.role !== "owner" || isOwner)}
                <button class="btn btn-sm btn-danger" on:click={() => removeMember(m)}>Remove</button>
              {/if}
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  {:else if tab === "general"}
    <section class="card">
      <h2>Workspace name</h2>
      <form class="row" on:submit|preventDefault={renameWorkspace}>
        <input class="input" bind:value={wsName} disabled={!isAdmin} aria-label="Workspace name" />
        {#if isAdmin}<button class="btn btn-primary">Save</button>{/if}
      </form>
      <p class="faint small">Slug: {data.workspace.slug}</p>
    </section>
    {#if isOwner}
      <section class="card danger-zone">
        <h2>Danger zone</h2>
        <p class="muted">Deleting the workspace removes all pages, databases and files for every member.</p>
        <button class="btn btn-danger" on:click={deleteWorkspace}>Delete workspace</button>
      </section>
    {/if}
  {:else if tab === "files"}
    {#if canUpload}
      <div class="row">
        <button class="btn btn-primary" disabled={uploading} on:click={() => fileInput.click()}>{uploading ? "Uploading…" : "Upload file"}</button>
        <input class="sr-only" type="file" bind:this={fileInput} on:change={upload} aria-label="Upload file" />
      </div>
    {/if}
    <table>
      <thead><tr><th>Name</th><th>Type</th><th>Size</th><th>Uploaded</th><th /></tr></thead>
      <tbody>
        {#each files as f (f.id)}
          <tr>
            <td>{f.name}</td>
            <td class="faint">{f.mime}</td>
            <td>{size(f.size)}</td>
            <td class="faint">{new Date(f.createdAt).toLocaleDateString()}</td>
            <td class="right">
              <button class="btn btn-sm" on:click={() => download(f)}>Download</button>
              {#if canUpload}<button class="btn btn-sm btn-danger" on:click={() => deleteFile(f)}>Delete</button>{/if}
            </td>
          </tr>
        {:else}
          <tr><td colspan="5" class="faint">No files uploaded yet.</td></tr>
        {/each}
      </tbody>
    </table>
  {:else if tab === "audit"}
    <table>
      <thead><tr><th>When</th><th>Who</th><th>What</th></tr></thead>
      <tbody>
        {#each audit as e (e.id)}
          <tr>
            <td class="faint nowrap">{new Date(e.createdAt).toLocaleString()}</td>
            <td>{e.actorName ?? e.actorEmail ?? "system"}</td>
            <td><code class="action">{describe(e)}</code></td>
          </tr>
        {:else}
          <tr><td colspan="3" class="faint">No activity yet.</td></tr>
        {/each}
      </tbody>
    </table>
  {:else if tab === "plugins" && isAdmin}
    <PluginsPanel workspaceId={data.workspace.id} />
  {:else if tab === "account"}
    <section class="card">
      <h2>Profile</h2>
      <form class="stack" on:submit|preventDefault={saveProfile}>
        <label>Name <input class="input" bind:value={profileName} /></label>
        <label>Email <input class="input" value={$session.user?.email ?? ""} disabled /></label>
        <h2>Change password</h2>
        <label>Current password <input class="input" type="password" bind:value={currentPassword} autocomplete="current-password" /></label>
        <label>New password <input class="input" type="password" bind:value={newPassword} minlength="8" autocomplete="new-password" /></label>
        <button class="btn btn-primary">Save</button>
      </form>
    </section>
  {/if}
</div>

<style>
  .settings {
    max-width: 860px;
    margin: 0 auto;
    padding: 56px 48px;
  }
  .tabs {
    display: flex;
    gap: 4px;
    border-bottom: 1px solid var(--border);
    margin: 16px 0 20px;
  }
  .tabs button {
    border: none;
    background: transparent;
    padding: 8px 10px;
    border-bottom: 2px solid transparent;
    color: var(--text-soft);
  }
  .tabs button.active {
    color: var(--text);
    border-bottom-color: var(--text);
  }
  .row {
    display: flex;
    gap: 8px;
    margin-bottom: 16px;
  }
  .narrow {
    width: auto;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: 14px;
  }
  th {
    text-align: left;
    font-weight: 500;
    color: var(--text-soft);
    border-bottom: 1px solid var(--border);
    padding: 6px 4px;
  }
  td {
    border-bottom: 1px solid var(--border);
    padding: 8px 4px;
  }
  .right {
    text-align: right;
    white-space: nowrap;
  }
  .nowrap {
    white-space: nowrap;
  }
  .who {
    font-weight: 500;
  }
  .small {
    font-size: 12px;
  }
  .card {
    background: var(--bg-soft);
    border-radius: 10px;
    padding: 16px 20px;
    margin-bottom: 16px;
  }
  .card h2 {
    font-size: 15px;
    margin: 0 0 10px;
  }
  .danger-zone {
    border: 1px solid rgba(224, 62, 62, 0.3);
  }
  .stack {
    display: grid;
    gap: 10px;
    max-width: 420px;
  }
  label {
    display: grid;
    gap: 4px;
    font-size: 13px;
    color: var(--text-soft);
  }
  .action {
    color: var(--text);
    background: var(--bg-soft);
  }
</style>
