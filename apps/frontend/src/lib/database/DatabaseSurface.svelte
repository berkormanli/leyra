<script lang="ts">
  import { onDestroy, onMount } from "svelte";
  import {
    applyView,
    canEdit,
    dbDocId,
    FILTER_OPS,
    PROPERTY_TYPES,
    TITLE_KEY,
    valueForGroup,
    VIEW_TYPES,
    type AwarenessState,
    type DbEntry,
    type DbProperty,
    type FilterRule,
    type SelectOption,
    type ServerMessage,
    type SortRule,
    type ViewConfig,
    type ViewType
  } from "@leyra/shared";
  import { databasesApi, workspacesApi, ApiError, type DatabaseDetail, type DbView, type Member } from "$lib/api";
  import { loadViewState, saveViewState, withOfflineCache } from "$lib/offline/db";
  import { createTransport } from "$lib/editor/y-transport";
  import { toast } from "$lib/components/toast";
  import TableView from "./views/TableView.svelte";
  import BoardView from "./views/BoardView.svelte";
  import GalleryView from "./views/GalleryView.svelte";
  import CellEditor from "./fields/CellEditor.svelte";
  import AutomationsPanel from "./AutomationsPanel.svelte";
  import { defaultGroupBy, defaultViewName, OPTION_COLORS, PROPERTY_LABELS, visibleProperties } from "./views/table";

  export let dbId: string;
  export let workspaceId: string;
  export let inline = false;
  export let initialViewId: string | undefined = undefined;
  export let initialEntryId: string | undefined = undefined;
  export let onViewChange: (viewId: string) => void = () => {};
  export let onMeta: (db: DatabaseDetail) => void = () => {};

  let detail: DatabaseDetail | null = null;
  let entries: DbEntry[] = [];
  let members: Member[] = [];
  let relationOptions: Record<string, Array<{ id: string; title: string }>> = {};
  let activeViewId: string | undefined;
  let loading = true;
  let error = "";
  let offline = false;
  let lastViewChange: { actorName?: string; viewName: string; at: number } | null = null;
  let peers: AwarenessState[] = [];
  let ownClientId: string | null = null;

  let showSettings = false;
  let showAutomations = false;
  let headerMenu: { property: DbProperty | null; x: number; y: number } | null = null;
  let addPropMenu: { x: number; y: number } | null = null;
  let newPropName = "";
  let newPropType: string = "text";
  let openEntryId: string | null = null;
  let renamingView: string | null = null;
  let viewNameDraft = "";

  $: role = detail?.role;
  $: editable = canEdit(role);
  $: properties = detail?.properties ?? [];
  $: views = detail?.views ?? [];
  $: activeView = views.find((v) => v.id === activeViewId) ?? views[0];
  $: config = (activeView?.config ?? {}) as ViewConfig;
  $: shownProps = visibleProperties(properties, config);
  $: rows = applyView(entries, properties, config);
  $: groupProp = defaultGroupBy(properties, config);
  $: openEntry = entries.find((e) => e.id === openEntryId) ?? null;
  $: viewers = peers.filter((p) => p.viewId);

  const transport = createTransport({ docId: dbDocId(dbId) });
  let refetchTimer: ReturnType<typeof setTimeout> | null = null;

  const loadAll = async () => {
    try {
      const [d, e] = await Promise.all([
        withOfflineCache(`db:${dbId}`, () => databasesApi.get(dbId)),
        withOfflineCache(`db:${dbId}:entries`, () => databasesApi.entries(dbId))
      ]);
      offline = Boolean((d as { _offline?: boolean })._offline);
      detail = d;
      entries = e;
      onMeta(d);
      error = "";
      await loadRelations();
      if (!members.length && properties.some((p) => p.type === "user")) members = await workspacesApi.members(workspaceId).catch(() => []);
    } catch (err) {
      error = err instanceof ApiError && err.status === 404 ? "This database doesn't exist or you don't have access." : (err as Error).message;
    } finally {
      loading = false;
    }
  };

  const loadRelations = async () => {
    const next: typeof relationOptions = {};
    for (const p of properties.filter((pp) => pp.type === "relation" && pp.config.dbId)) {
      const target = p.config.dbId as string;
      const list = target === dbId ? entries : await databasesApi.entries(target).catch(() => []);
      next[p.id] = list.map((e) => ({ id: e.id, title: e.title }));
    }
    relationOptions = next;
  };

  const scheduleRefetch = () => {
    if (refetchTimer) clearTimeout(refetchTimer);
    refetchTimer = setTimeout(() => void loadAll(), 150);
  };

  const handleMessage = (msg: ServerMessage) => {
    if (msg.type === "ready") {
      ownClientId = msg.clientId;
      if (activeView) transport.send({ type: "awareness", payload: { clientId: msg.clientId, user: { id: "", name: "", color: "" }, viewId: activeView.id, tool: "database" } });
    } else if (msg.type === "doc_changed") {
      if (msg.reason === "deleted") error = "This database was deleted.";
      else scheduleRefetch();
    } else if (msg.type === "view_select") {
      const view = views.find((v) => v.id === msg.viewId);
      if (view) lastViewChange = { actorName: msg.actorName, viewName: view.name, at: msg.serverTime };
    } else if (msg.type === "awareness") {
      const map = new Map(peers.map((p) => [p.clientId, p]));
      for (const s of msg.states) if (s.clientId !== ownClientId) map.set(s.clientId, s);
      for (const id of msg.removed ?? []) map.delete(id);
      peers = Array.from(map.values());
    }
  };

  onMount(async () => {
    const saved = await loadViewState<{ viewId?: string }>(dbId).catch(() => null);
    await loadAll();
    activeViewId = initialViewId ?? saved?.viewId ?? detail?.preferredViewId ?? detail?.views[0]?.id;
    if (initialEntryId && entries.some((e) => e.id === initialEntryId)) openEntryId = initialEntryId;
    transport.connect(handleMessage);
  });

  onDestroy(() => {
    transport.disconnect();
    if (refetchTimer) clearTimeout(refetchTimer);
    if (saveTimer) clearTimeout(saveTimer);
  });

  const selectView = (view: DbView) => {
    activeViewId = view.id;
    onViewChange(view.id);
    void saveViewState(dbId, { viewId: view.id }).catch(() => undefined);
    void databasesApi.selectView(dbId, view.id).catch(() => undefined);
    transport.send({ type: "view_select", viewId: view.id });
    transport.send({ type: "awareness", payload: { clientId: ownClientId ?? "", user: { id: "", name: "", color: "" }, viewId: view.id, tool: "database" } });
  };

  let saveTimer: ReturnType<typeof setTimeout> | null = null;
  /** Updates the active view config locally right away; editors persist it (debounced). */
  const patchConfig = (patch: Partial<ViewConfig>) => {
    if (!activeView || !detail) return;
    const nextConfig = { ...activeView.config, ...patch } as ViewConfig;
    detail = { ...detail, views: detail.views.map((v) => (v.id === activeView!.id ? { ...v, config: nextConfig } : v)) };
    void saveViewState(dbId, { viewId: activeView.id, [`config:${activeView.id}`]: nextConfig }).catch(() => undefined);
    if (!editable) return;
    const viewId = activeView.id;
    if (saveTimer) clearTimeout(saveTimer);
    saveTimer = setTimeout(() => {
      databasesApi.updateView(dbId, viewId, { config: nextConfig }).catch((err) => toast.error(`Couldn't save view: ${(err as Error).message}`));
    }, 500);
  };

  const addView = async (type: ViewType) => {
    try {
      const view = await databasesApi.saveView(dbId, {
        name: defaultViewName(type, views.map((v) => v.name)),
        type,
        config: type === "board" && groupProp ? { groupBy: groupProp.id } : {}
      });
      if (detail) detail = { ...detail, views: [...detail.views, view] };
      selectView(view);
    } catch (err) {
      toast.error((err as Error).message);
    }
  };

  const renameView = async (view: DbView) => {
    renamingView = null;
    const name = viewNameDraft.trim();
    if (!name || name === view.name) return;
    try {
      const updated = await databasesApi.updateView(dbId, view.id, { name });
      if (detail) detail = { ...detail, views: detail.views.map((v) => (v.id === view.id ? updated : v)) };
    } catch (err) {
      toast.error((err as Error).message);
    }
  };

  const deleteView = async (view: DbView) => {
    if (!confirm(`Delete view "${view.name}"?`)) return;
    try {
      await databasesApi.removeView(dbId, view.id);
      if (detail) detail = { ...detail, views: detail.views.filter((v) => v.id !== view.id) };
      if (activeViewId === view.id && detail?.views[0]) selectView(detail.views[0]);
    } catch (err) {
      toast.error((err as Error).message);
    }
  };

  const changeViewType = async (type: ViewType) => {
    if (!activeView || !editable) return;
    const updated = await databasesApi.updateView(dbId, activeView.id, { type }).catch((err) => (toast.error(err.message), null));
    if (updated && detail) detail = { ...detail, views: detail.views.map((v) => (v.id === updated.id ? updated : v)) };
  };

  // ---- entries ----
  const updateEntry = async (entry: DbEntry, patch: { title?: string; values?: Record<string, unknown> }) => {
    const previous = entries;
    entries = entries.map((e) => (e.id === entry.id ? { ...e, title: patch.title ?? e.title, values: { ...e.values, ...(patch.values ?? {}) } } : e));
    try {
      const saved = await databasesApi.updateEntry(dbId, entry.id, patch);
      entries = entries.map((e) => (e.id === saved.id ? saved : e));
    } catch (err) {
      entries = previous;
      toast.error((err as ApiError).details ? String((err as ApiError).details) : (err as Error).message);
    }
  };

  const addEntry = async (values: Record<string, unknown> = {}) => {
    try {
      // New rows satisfy the active filters where possible so they don't vanish immediately.
      const seeded: Record<string, unknown> = { ...values };
      for (const f of config.filters ?? []) {
        if (f.op === "equals" && f.propertyId !== TITLE_KEY && seeded[f.propertyId] === undefined) seeded[f.propertyId] = f.value;
        if (f.op === "checked") seeded[f.propertyId] = true;
      }
      const entry = await databasesApi.addEntry(dbId, { title: "", values: seeded });
      entries = [...entries, entry];
      openEntryId = entry.id;
    } catch (err) {
      toast.error((err as Error).message);
    }
  };

  const deleteEntry = async (entry: DbEntry) => {
    entries = entries.filter((e) => e.id !== entry.id);
    if (openEntryId === entry.id) openEntryId = null;
    await databasesApi.removeEntry(dbId, entry.id).catch((err) => {
      toast.error((err as Error).message);
      void loadAll();
    });
  };

  const moveCard = (entry: DbEntry, groupKey: string) => {
    if (!groupProp) return;
    void updateEntry(entry, { values: { [groupProp.id]: valueForGroup(groupProp, groupKey) } });
  };

  // ---- properties ----
  const addOption = async (property: DbProperty, name: string): Promise<SelectOption | null> => {
    const options = property.config.options ?? [];
    const next = [...options, { id: crypto.randomUUID(), name, color: OPTION_COLORS[options.length % OPTION_COLORS.length] }];
    try {
      const updated = await databasesApi.updateProperty(dbId, property.id, { config: { ...property.config, options: next } });
      if (detail) detail = { ...detail, properties: detail.properties.map((p) => (p.id === updated.id ? updated : p)) };
      return updated.config.options?.find((o) => o.name === name) ?? null;
    } catch (err) {
      toast.error((err as Error).message);
      return null;
    }
  };

  const createProperty = async () => {
    const name = newPropName.trim();
    if (!name) return;
    try {
      const property = await databasesApi.addProperty(dbId, {
        name,
        type: newPropType,
        config: newPropType === "relation" ? { dbId } : newPropType === "select" || newPropType === "multi_select" ? { options: [] } : {}
      });
      if (detail) detail = { ...detail, properties: [...detail.properties, property] };
      if (config.visibleProperties?.length) patchConfig({ visibleProperties: [...config.visibleProperties, property.id] });
      addPropMenu = null;
      newPropName = "";
      newPropType = "text";
    } catch (err) {
      toast.error((err as Error).message);
    }
  };

  const renameProperty = async (property: DbProperty) => {
    const name = prompt("Property name", property.name)?.trim();
    if (!name || name === property.name) return;
    const updated = await databasesApi.updateProperty(dbId, property.id, { name }).catch((err) => (toast.error(err.message), null));
    if (updated && detail) detail = { ...detail, properties: detail.properties.map((p) => (p.id === updated.id ? updated : p)) };
  };

  const changePropertyType = async (property: DbProperty, type: string) => {
    if (type === property.type) return;
    if (!confirm(`Change "${property.name}" to ${PROPERTY_LABELS[type]}? Existing values in this column will be cleared.`)) return;
    const updated = await databasesApi.updateProperty(dbId, property.id, { type }).catch((err) => (toast.error(err.message), null));
    if (updated) await loadAll();
  };

  const deleteProperty = async (property: DbProperty) => {
    if (!confirm(`Delete property "${property.name}" and all its values?`)) return;
    await databasesApi.removeProperty(dbId, property.id).catch((err) => toast.error(err.message));
    headerMenu = null;
    await loadAll();
  };

  const sortBy = (propertyId: string, direction: SortRule["direction"]) => {
    patchConfig({ sorts: [{ propertyId, direction }], sortBy: undefined });
    headerMenu = null;
  };

  const hideProperty = (property: DbProperty) => {
    const current = config.visibleProperties?.length ? config.visibleProperties : properties.map((p) => p.id);
    patchConfig({ visibleProperties: current.filter((id) => id !== property.id) });
    headerMenu = null;
  };

  const toggleVisible = (property: DbProperty, visible: boolean) => {
    const current = config.visibleProperties?.length ? config.visibleProperties : properties.map((p) => p.id);
    const next = visible ? [...current.filter((id) => id !== property.id), property.id] : current.filter((id) => id !== property.id);
    patchConfig({ visibleProperties: next.length === properties.length ? [] : next });
  };

  const addFilter = () => {
    const first = properties[0];
    patchConfig({ filters: [...(config.filters ?? []), { propertyId: first?.id ?? TITLE_KEY, op: "contains", value: "" }] });
  };
  const updateFilter = (i: number, patch: Partial<FilterRule>) => {
    const filters = [...(config.filters ?? [])];
    filters[i] = { ...filters[i], ...patch };
    patchConfig({ filters });
  };
  const removeFilter = (i: number) => patchConfig({ filters: (config.filters ?? []).filter((_, idx) => idx !== i) });

  const openAt = (anchor: HTMLElement) => {
    const rect = anchor.getBoundingClientRect();
    return { x: rect.left + window.scrollX, y: rect.bottom + window.scrollY + 4 };
  };

  const onWindowClick = (e: MouseEvent) => {
    const target = e.target as HTMLElement;
    if (!target.closest(".popover") && !target.closest(".th") && !target.closest(".add-prop-trigger")) {
      headerMenu = null;
      addPropMenu = null;
    }
  };

  const asViewType = (value: string) => value as ViewType;
  const asOp = (value: string) => value as FilterRule["op"];

  const OP_LABELS: Record<string, string> = {
    equals: "is",
    not_equals: "is not",
    contains: "contains",
    not_contains: "does not contain",
    is_empty: "is empty",
    is_not_empty: "is not empty",
    gt: ">",
    gte: "≥",
    lt: "<",
    lte: "≤",
    checked: "is checked",
    unchecked: "is unchecked"
  };
  const NO_VALUE_OPS = new Set(["is_empty", "is_not_empty", "checked", "unchecked"]);
  const VIEW_ICONS: Record<string, string> = { table: "▦", board: "▥", gallery: "▤" };
</script>

<svelte:window on:click={onWindowClick} />

<div class="surface" class:inline>
  {#if loading}
    <p class="faint">Loading database…</p>
  {:else if error}
    <p class="error-text">{error}</p>
  {:else if detail}
    <div class="view-bar">
      <div class="tabs" role="tablist">
        {#each views as view (view.id)}
          {#if renamingView === view.id}
            <input class="input tab-input" bind:value={viewNameDraft} on:blur={() => renameView(view)} on:keydown={(e) => e.key === "Enter" && renameView(view)} aria-label="View name" />
          {:else}
            <button
              class="tab"
              class:active={view.id === activeView?.id}
              role="tab"
              aria-selected={view.id === activeView?.id}
              on:click={() => selectView(view)}
              on:dblclick={() => {
                if (!editable) return;
                renamingView = view.id;
                viewNameDraft = view.name;
              }}
            >
              <span class="faint">{VIEW_ICONS[view.type]}</span>
              {view.name}
              {#each viewers.filter((p) => p.viewId === view.id) as peer (peer.clientId)}
                <span class="dot" style="background:{peer.user.color}" title="{peer.user.name} is here" />
              {/each}
            </button>
          {/if}
        {/each}
        {#if editable}
          <div class="add-view">
            {#each VIEW_TYPES as type}
              <button class="btn btn-sm btn-ghost" on:click={() => addView(type)} title="Add {type} view">+ {type}</button>
            {/each}
          </div>
        {/if}
      </div>
      <div class="bar-actions">
        {#if offline}<span class="tag">Offline copy</span>{/if}
        <button class="btn btn-sm btn-ghost" class:on={showSettings} on:click={() => (showSettings = !showSettings)}>
          Filter{config.filters?.length ? ` · ${config.filters.length}` : ""} / Sort
        </button>
        {#if !inline}<button class="btn btn-sm btn-ghost" on:click={() => (showAutomations = true)}>⚡ Automations</button>{/if}
        {#if editable}<button class="btn btn-sm btn-primary" on:click={() => addEntry()}>New</button>{/if}
      </div>
    </div>

    {#if lastViewChange}
      <p class="view-activity faint" aria-live="polite">
        {lastViewChange.actorName ?? "Someone"} switched to {lastViewChange.viewName} · {new Date(lastViewChange.at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}
      </p>
    {/if}

    {#if showSettings && activeView}
      <div class="settings">
        <div class="setting-row">
          <span class="setting-label">Layout</span>
          <select class="input" value={activeView.type} disabled={!editable} on:change={(e) => changeViewType(asViewType(e.currentTarget.value))}>
            {#each VIEW_TYPES as type}<option value={type}>{type}</option>{/each}
          </select>
          {#if editable}
            <button class="btn btn-sm" on:click={() => { renamingView = activeView?.id ?? null; viewNameDraft = activeView?.name ?? ""; }}>Rename</button>
            <button class="btn btn-sm btn-danger" on:click={() => activeView && deleteView(activeView)} disabled={views.length <= 1}>Delete view</button>
          {/if}
        </div>
        <div class="setting-row">
          <span class="setting-label">Sort</span>
          <select class="input" value={(config.sorts?.[0]?.propertyId) ?? ""} on:change={(e) => e.currentTarget.value ? patchConfig({ sorts: [{ propertyId: e.currentTarget.value, direction: config.sorts?.[0]?.direction ?? "asc" }], sortBy: undefined }) : patchConfig({ sorts: [], sortBy: undefined })}>
            <option value="">Manual</option>
            <option value={TITLE_KEY}>Name</option>
            {#each properties as p (p.id)}<option value={p.id}>{p.name}</option>{/each}
          </select>
          {#if config.sorts?.[0]}
            <select class="input" value={config.sorts[0].direction} on:change={(e) => config.sorts?.[0] && patchConfig({ sorts: [{ ...config.sorts[0], direction: e.currentTarget.value === "desc" ? "desc" : "asc" }] })}>
              <option value="asc">Ascending</option>
              <option value="desc">Descending</option>
            </select>
          {/if}
        </div>
        {#if activeView.type === "board"}
          <div class="setting-row">
            <span class="setting-label">Group by</span>
            <select class="input" value={groupProp?.id ?? ""} on:change={(e) => patchConfig({ groupBy: e.currentTarget.value })}>
              {#each properties.filter((p) => ["select", "multi_select", "checkbox", "user", "text"].includes(p.type)) as p (p.id)}<option value={p.id}>{p.name}</option>{/each}
            </select>
          </div>
        {/if}
        {#if activeView.type === "gallery"}
          <div class="setting-row">
            <span class="setting-label">Card text</span>
            <select class="input" value={config.descriptionField ?? ""} on:change={(e) => patchConfig({ descriptionField: e.currentTarget.value || undefined })}>
              <option value="">None</option>
              {#each properties as p (p.id)}<option value={p.id}>{p.name}</option>{/each}
            </select>
          </div>
        {/if}
        <div class="setting-row filters">
          <span class="setting-label">Filters</span>
          <div class="filter-list">
            {#each config.filters ?? [] as rule, i}
              <div class="filter">
                <select class="input" value={rule.propertyId} on:change={(e) => updateFilter(i, { propertyId: e.currentTarget.value })}>
                  <option value={TITLE_KEY}>Name</option>
                  {#each properties as p (p.id)}<option value={p.id}>{p.name}</option>{/each}
                </select>
                <select class="input" value={rule.op} on:change={(e) => updateFilter(i, { op: asOp(e.currentTarget.value) })}>
                  {#each FILTER_OPS as op}<option value={op}>{OP_LABELS[op]}</option>{/each}
                </select>
                {#if !NO_VALUE_OPS.has(rule.op)}
                  {@const prop = properties.find((p) => p.id === rule.propertyId)}
                  {#if prop && (prop.type === "select" || prop.type === "multi_select")}
                    <select class="input" value={String(rule.value ?? "")} on:change={(e) => updateFilter(i, { value: e.currentTarget.value })}>
                      <option value="">—</option>
                      {#each prop.config.options ?? [] as o (o.id)}<option value={o.id}>{o.name}</option>{/each}
                    </select>
                  {:else}
                    <input class="input" value={String(rule.value ?? "")} placeholder="Value" on:input={(e) => updateFilter(i, { value: e.currentTarget.value })} />
                  {/if}
                {/if}
                <button class="btn btn-sm btn-ghost" aria-label="Remove filter" on:click={() => removeFilter(i)}>✕</button>
              </div>
            {/each}
            <button class="btn btn-sm" on:click={addFilter}>+ Add filter</button>
          </div>
        </div>
        <div class="setting-row">
          <span class="setting-label">Properties</span>
          <div class="chips">
            {#each properties as p (p.id)}
              <label class="chip">
                <input type="checkbox" checked={shownProps.some((s) => s.id === p.id)} on:change={(e) => toggleVisible(p, e.currentTarget.checked)} />
                {p.name}
              </label>
            {/each}
          </div>
        </div>
      </div>
    {/if}

    <div class="view-body">
      {#if activeView?.type === "board"}
        <BoardView entries={rows} groupBy={groupProp} properties={shownProps} readOnly={!editable} onMove={moveCard} onAdd={(key) => groupProp && addEntry({ [groupProp.id]: valueForGroup(groupProp, key) })} onOpen={(e) => (openEntryId = e.id)} />
      {:else if activeView?.type === "gallery"}
        <GalleryView entries={rows} properties={shownProps} descriptionField={config.descriptionField} readOnly={!editable} onOpen={(e) => (openEntryId = e.id)} onAdd={() => addEntry()} />
      {:else}
        <TableView
          {rows}
          properties={shownProps}
          readOnly={!editable}
          compact={inline}
          {relationOptions}
          {members}
          onUpdate={updateEntry}
          onAdd={() => addEntry()}
          onDelete={deleteEntry}
          onOpen={(e) => (openEntryId = e.id)}
          onAddOption={addOption}
          onHeader={(property, anchor) => (headerMenu = { property, ...openAt(anchor) })}
          onAddProperty={editable ? (anchor) => (addPropMenu = openAt(anchor)) : null}
        />
      {/if}
    </div>
  {/if}
</div>

{#if headerMenu}
  <div class="popover" style="left:{headerMenu.x}px; top:{headerMenu.y}px">
    {#if headerMenu.property}
      {@const p = headerMenu.property}
      <div class="menu-label">{p.name} · {PROPERTY_LABELS[p.type]}</div>
      {#if editable}
        <button class="menu-item" on:click={() => p && renameProperty(p)}>Rename</button>
        <div class="menu-label">Type</div>
        <select class="input type-select" value={p.type} on:change={(e) => p && changePropertyType(p, e.currentTarget.value)}>
          {#each PROPERTY_TYPES as t}<option value={t}>{PROPERTY_LABELS[t]}</option>{/each}
        </select>
      {/if}
      <button class="menu-item" on:click={() => p && sortBy(p.id, "asc")}>Sort ascending</button>
      <button class="menu-item" on:click={() => p && sortBy(p.id, "desc")}>Sort descending</button>
      <button class="menu-item" on:click={() => p && hideProperty(p)}>Hide in view</button>
      {#if editable}<button class="menu-item danger" on:click={() => p && deleteProperty(p)}>Delete property</button>{/if}
    {:else}
      <button class="menu-item" on:click={() => sortBy(TITLE_KEY, "asc")}>Sort ascending</button>
      <button class="menu-item" on:click={() => sortBy(TITLE_KEY, "desc")}>Sort descending</button>
    {/if}
  </div>
{/if}

{#if addPropMenu}
  <form class="popover add-prop" style="left:{addPropMenu.x - 200}px; top:{addPropMenu.y}px" on:submit|preventDefault={createProperty}>
    <div class="menu-label">New property</div>
    <!-- svelte-ignore a11y-autofocus -->
    <input class="input" placeholder="Property name" bind:value={newPropName} autofocus aria-label="Property name" />
    <select class="input" bind:value={newPropType} aria-label="Property type">
      {#each PROPERTY_TYPES as t}<option value={t}>{PROPERTY_LABELS[t]}</option>{/each}
    </select>
    <button class="btn btn-primary" type="submit">Add property</button>
  </form>
{/if}

{#if showAutomations && detail}
  <AutomationsPanel {dbId} {workspaceId} {properties} {editable} onClose={() => (showAutomations = false)} />
{/if}

{#if openEntry && detail}
  <aside class="drawer" aria-label="Entry details">
    <header>
      <button class="btn btn-sm btn-ghost" on:click={() => (openEntryId = null)} aria-label="Close">✕</button>
      {#if editable}<button class="btn btn-sm btn-danger" on:click={() => openEntry && deleteEntry(openEntry)}>Delete</button>{/if}
    </header>
    <input
      class="entry-title"
      value={openEntry.title}
      placeholder="Untitled"
      readonly={!editable}
      aria-label="Entry name"
      on:change={(e) => openEntry && updateEntry(openEntry, { title: e.currentTarget.value })}
    />
    <dl>
      {#each properties as property (property.id)}
        <dt>{property.name}</dt>
        <dd>
          <CellEditor
            {property}
            {members}
            readOnly={!editable}
            value={openEntry.values[property.id]}
            relationOptions={relationOptions[property.id] ?? []}
            onAddOption={(name) => addOption(property, name)}
            onCommit={(value) => openEntry && updateEntry(openEntry, { values: { [property.id]: value } })}
          />
        </dd>
      {/each}
    </dl>
    {#if editable}
      <button class="btn btn-sm add-prop-trigger" on:click={(e) => (addPropMenu = openAt(e.currentTarget))}>+ Add a property</button>
    {/if}
  </aside>
{/if}

<style>
  .surface {
    width: 100%;
  }
  .view-bar {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 8px;
    border-bottom: 1px solid var(--border);
    margin-bottom: 8px;
    flex-wrap: wrap;
  }
  .tabs {
    display: flex;
    align-items: center;
    gap: 2px;
    flex-wrap: wrap;
  }
  .tab {
    border: none;
    background: transparent;
    padding: 6px 8px;
    font-size: 14px;
    color: var(--text-soft);
    border-bottom: 2px solid transparent;
    display: inline-flex;
    gap: 6px;
    align-items: center;
  }
  .tab.active {
    color: var(--text);
    border-bottom-color: var(--text);
  }
  .tab-input {
    width: 140px;
    padding: 2px 6px;
  }
  .add-view {
    display: none;
  }
  .tabs:hover .add-view {
    display: inline-flex;
  }
  .bar-actions {
    display: flex;
    gap: 6px;
    align-items: center;
    padding-bottom: 4px;
  }
  .on {
    background: var(--bg-active);
  }
  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
  }
  .view-activity {
    font-size: 12px;
    margin: 0 0 6px;
  }
  .settings {
    background: var(--bg-soft);
    border-radius: var(--radius);
    padding: 10px 12px;
    margin-bottom: 10px;
    display: grid;
    gap: 8px;
  }
  .setting-row {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }
  .setting-row .input {
    width: auto;
    padding: 3px 8px;
    font-size: 13px;
  }
  .setting-label {
    width: 80px;
    font-size: 13px;
    color: var(--text-soft);
  }
  .filters {
    align-items: flex-start;
  }
  .filter-list {
    display: grid;
    gap: 6px;
  }
  .filter {
    display: flex;
    gap: 6px;
    align-items: center;
  }
  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }
  .chip {
    font-size: 13px;
    display: inline-flex;
    gap: 4px;
    align-items: center;
  }
  .add-prop {
    display: grid;
    gap: 6px;
    width: 240px;
    padding: 8px;
  }
  .type-select {
    margin: 2px 8px 6px;
    width: calc(100% - 16px);
  }
  .drawer {
    position: fixed;
    top: 0;
    right: 0;
    bottom: 0;
    width: min(460px, 100vw);
    background: var(--bg);
    box-shadow: var(--shadow);
    z-index: 40;
    padding: 12px 24px;
    overflow-y: auto;
  }
  .drawer header {
    display: flex;
    justify-content: space-between;
  }
  .entry-title {
    font-size: 28px;
    font-weight: 700;
    border: none;
    outline: none;
    width: 100%;
    background: transparent;
    margin: 12px 0;
  }
  dl {
    display: grid;
    grid-template-columns: 120px 1fr;
    gap: 2px 8px;
    align-items: center;
  }
  dt {
    font-size: 14px;
    color: var(--text-soft);
  }
  dd {
    margin: 0;
    border-radius: 4px;
  }
  dd:hover {
    background: var(--bg-hover);
  }
</style>
