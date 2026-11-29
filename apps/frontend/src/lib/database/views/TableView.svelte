<script lang="ts">
  import type { DbEntry, DbProperty, SelectOption } from "@leyra/shared";
  import CellEditor from "../fields/CellEditor.svelte";
  import { PROPERTY_LABELS } from "./table";

  export let rows: DbEntry[] = [];
  export let properties: DbProperty[] = [];
  export let readOnly = false;
  export let compact = false;
  export let onUpdate: (entry: DbEntry, patch: { title?: string; values?: Record<string, unknown> }) => void = () => {};
  export let onAdd: (() => void) | null = null;
  export let onDelete: (entry: DbEntry) => void = () => {};
  export let onOpen: (entry: DbEntry) => void = () => {};
  export let onHeader: (property: DbProperty | null, anchor: HTMLElement) => void = () => {};
  export let onAddProperty: ((anchor: HTMLElement) => void) | null = null;
  export let onAddOption: (property: DbProperty, name: string) => Promise<SelectOption | null> = async () => null;
  export let relationOptions: Record<string, Array<{ id: string; title: string }>> = {};
  export let members: Array<{ userId: string; name: string | null; email: string }> = [];

  let editingTitle: string | null = null;
  let titleDraft = "";

  const startTitle = (entry: DbEntry) => {
    if (readOnly) return;
    editingTitle = entry.id;
    titleDraft = entry.title;
  };
  const commitTitle = (entry: DbEntry) => {
    if (editingTitle !== entry.id) return;
    editingTitle = null;
    if (titleDraft.trim() !== entry.title) onUpdate(entry, { title: titleDraft });
  };
  const focus = (node: HTMLInputElement) => node.focus();
</script>

<div class="table-wrap" class:compact>
  <table>
    <thead>
      <tr>
        <th class="title-col">
          <button class="th" on:click={(e) => onHeader(null, e.currentTarget)}><span class="ptype">Aa</span> Name</button>
        </th>
        {#each properties as property (property.id)}
          <th>
            <button class="th" on:click={(e) => onHeader(property, e.currentTarget)} title={PROPERTY_LABELS[property.type]}>
              <span class="ptype">{PROPERTY_LABELS[property.type]?.slice(0, 1) ?? "?"}</span>
              {property.name}
            </button>
          </th>
        {/each}
        {#if onAddProperty && !readOnly}
          <th class="add-col"><button class="th" aria-label="Add property" on:click={(e) => onAddProperty?.(e.currentTarget)}>+</button></th>
        {/if}
      </tr>
    </thead>
    <tbody>
      {#each rows as entry (entry.id)}
        <tr data-entry-id={entry.id}>
          <td class="title-col">
            {#if editingTitle === entry.id}
              <input class="input inline" bind:value={titleDraft} use:focus on:blur={() => commitTitle(entry)} on:keydown={(e) => e.key === "Enter" && commitTitle(entry)} aria-label="Name" />
            {:else}
              <div class="title-cell">
                <button class="title-btn" on:click={() => startTitle(entry)}>{entry.title || "Untitled"}</button>
                <span class="row-actions">
                  <button class="btn btn-sm" on:click={() => onOpen(entry)}>Open</button>
                  {#if !readOnly}<button class="btn btn-sm btn-ghost" aria-label="Delete row" on:click={() => onDelete(entry)}>✕</button>{/if}
                </span>
              </div>
            {/if}
          </td>
          {#each properties as property (property.id)}
            <td>
              <CellEditor
                {property}
                {readOnly}
                {members}
                value={entry.values[property.id]}
                relationOptions={relationOptions[property.id] ?? []}
                onAddOption={(name) => onAddOption(property, name)}
                onCommit={(value) => onUpdate(entry, { values: { [property.id]: value } })}
              />
            </td>
          {/each}
          {#if onAddProperty && !readOnly}<td />{/if}
        </tr>
      {/each}
    </tbody>
  </table>
  {#if rows.length === 0}
    <p class="empty">No entries match this view.</p>
  {/if}
  {#if onAdd && !readOnly}
    <button class="add-row" on:click={onAdd}>+ New</button>
  {/if}
</div>

<style>
  .table-wrap {
    overflow-x: auto;
    width: 100%;
  }
  table {
    border-collapse: collapse;
    min-width: 100%;
    font-size: 14px;
  }
  th,
  td {
    border: 1px solid var(--border);
    border-left: none;
    padding: 0;
    min-width: 140px;
    max-width: 320px;
    vertical-align: middle;
  }
  tr > :last-child {
    border-right: none;
  }
  th {
    font-weight: 500;
    color: var(--text-soft);
    text-align: left;
  }
  .title-col {
    min-width: 240px;
  }
  .add-col {
    min-width: 40px;
    width: 40px;
  }
  .th {
    border: none;
    background: transparent;
    width: 100%;
    text-align: left;
    padding: 6px 8px;
    color: inherit;
    display: flex;
    gap: 6px;
    align-items: center;
    white-space: nowrap;
  }
  .th:hover {
    background: var(--bg-hover);
  }
  .ptype {
    font-size: 11px;
    color: var(--text-faint);
    width: 16px;
  }
  .title-cell {
    display: flex;
    align-items: center;
    gap: 4px;
    padding-right: 4px;
  }
  .title-btn {
    border: none;
    background: transparent;
    text-align: left;
    flex: 1;
    padding: 4px 8px;
    min-height: 30px;
    font-weight: 500;
  }
  .row-actions {
    display: none;
    gap: 4px;
  }
  tr:hover .row-actions {
    display: inline-flex;
  }
  tr:hover td {
    background: var(--bg-soft);
  }
  .add-row {
    border: none;
    background: transparent;
    color: var(--text-soft);
    padding: 6px 8px;
    width: 100%;
    text-align: left;
  }
  .add-row:hover {
    background: var(--bg-hover);
  }
  .empty {
    color: var(--text-faint);
    font-size: 14px;
    padding: 8px;
    margin: 0;
  }
  .compact th,
  .compact td {
    min-width: 110px;
  }
</style>
