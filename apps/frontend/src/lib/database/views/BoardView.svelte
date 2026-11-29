<script lang="ts">
  import { formatValue, groupEntries, type DbEntry, type DbProperty } from "@leyra/shared";
  import { tagStyle } from "./table";

  export let entries: DbEntry[] = [];
  export let groupBy: DbProperty | undefined = undefined;
  export let properties: DbProperty[] = [];
  export let readOnly = false;
  export let onMove: (entry: DbEntry, groupKey: string) => void = () => {};
  export let onAdd: (groupKey: string) => void = () => {};
  export let onOpen: (entry: DbEntry) => void = () => {};

  let dragId: string | null = null;
  let overKey: string | null = null;

  $: columns = groupEntries(entries, groupBy);
  $: cardProps = properties.filter((p) => p.id !== groupBy?.id).slice(0, 3);

  const drop = (key: string) => {
    const entry = entries.find((e) => e.id === dragId);
    dragId = null;
    overKey = null;
    if (entry) onMove(entry, key);
  };
</script>

<div class="board">
  {#if !groupBy}
    <p class="faint">Add a select or checkbox property to group cards.</p>
  {/if}
  {#each columns as column (column.key)}
    <section
      class="column"
      class:over={overKey === column.key}
      aria-label={column.label}
      on:dragover|preventDefault={() => (overKey = column.key)}
      on:dragleave={() => overKey === column.key && (overKey = null)}
      on:drop|preventDefault={() => drop(column.key)}
    >
      <header class="column-header">
        <span class="tag" style={tagStyle(column.color)}>{column.label}</span>
        <span class="faint count">{column.entries.length}</span>
      </header>
      {#each column.entries as entry (entry.id)}
        <article
          class="card"
          draggable={!readOnly}
          on:dragstart={() => (dragId = entry.id)}
          on:dragend={() => (dragId = null)}
        >
          <button class="card-title" on:click={() => onOpen(entry)}>{entry.title || "Untitled"}</button>
          {#each cardProps as p (p.id)}
            {@const text = formatValue(p, entry.values[p.id])}
            {#if text}<div class="card-prop"><span class="faint">{p.name}</span> {text}</div>{/if}
          {/each}
        </article>
      {/each}
      {#if !readOnly}
        <button class="add" on:click={() => onAdd(column.key)}>+ New</button>
      {/if}
    </section>
  {/each}
</div>

<style>
  .board {
    display: flex;
    gap: 12px;
    overflow-x: auto;
    padding-bottom: 8px;
    align-items: flex-start;
  }
  .column {
    flex: 0 0 260px;
    background: var(--bg-soft);
    border-radius: var(--radius);
    padding: 8px;
    display: flex;
    flex-direction: column;
    gap: 6px;
    min-height: 80px;
  }
  .column.over {
    outline: 2px solid var(--accent-soft);
  }
  .column-header {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 2px 2px 6px;
  }
  .count {
    font-size: 13px;
  }
  .card {
    background: var(--bg);
    border-radius: var(--radius);
    box-shadow: 0 0 0 1px var(--border), 0 1px 2px rgba(15, 15, 15, 0.08);
    padding: 8px 10px;
    cursor: grab;
  }
  .card-title {
    border: none;
    background: transparent;
    padding: 0;
    font-weight: 500;
    text-align: left;
    width: 100%;
  }
  .card-prop {
    font-size: 12px;
    margin-top: 2px;
  }
  .add {
    border: none;
    background: transparent;
    color: var(--text-soft);
    text-align: left;
    padding: 4px;
    border-radius: 4px;
  }
  .add:hover {
    background: var(--bg-hover);
  }
</style>
