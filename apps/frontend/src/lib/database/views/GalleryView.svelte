<script lang="ts">
  import { formatValue, type DbEntry, type DbProperty } from "@leyra/shared";

  export let entries: DbEntry[] = [];
  export let properties: DbProperty[] = [];
  export let descriptionField: string | undefined = undefined;
  export let readOnly = false;
  export let onOpen: (entry: DbEntry) => void = () => {};
  export let onAdd: (() => void) | null = null;

  $: description = properties.find((p) => p.id === descriptionField || p.name === descriptionField);
  $: others = properties.filter((p) => p.id !== description?.id).slice(0, 3);
</script>

<div class="gallery">
  {#each entries as card (card.id)}
    <button class="card" on:click={() => onOpen(card)}>
      <div class="cover">{(card.title || "U").slice(0, 1).toUpperCase()}</div>
      <div class="body">
        <h3>{card.title || "Untitled"}</h3>
        {#if description && formatValue(description, card.values[description.id])}
          <p>{formatValue(description, card.values[description.id])}</p>
        {/if}
        {#each others as p (p.id)}
          {@const text = formatValue(p, card.values[p.id])}
          {#if text}<div class="prop"><span class="faint">{p.name}</span> {text}</div>{/if}
        {/each}
      </div>
    </button>
  {:else}
    <p class="faint">No cards</p>
  {/each}
  {#if onAdd && !readOnly}
    <button class="card add" on:click={onAdd}>+ New</button>
  {/if}
</div>

<style>
  .gallery {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(200px, 1fr));
    gap: 12px;
  }
  .card {
    border: none;
    text-align: left;
    padding: 0;
    border-radius: var(--radius);
    overflow: hidden;
    background: var(--bg);
    box-shadow: 0 0 0 1px var(--border), 0 2px 4px rgba(15, 15, 15, 0.06);
  }
  .card:hover {
    background: var(--bg-soft);
  }
  .cover {
    height: 72px;
    background: linear-gradient(135deg, var(--accent-soft), var(--bg-soft));
    display: grid;
    place-items: center;
    font-size: 28px;
    color: var(--text-soft);
  }
  .body {
    padding: 8px 10px 10px;
  }
  h3 {
    font-size: 14px;
    margin: 0 0 4px;
  }
  p {
    margin: 0 0 4px;
    font-size: 13px;
    color: var(--text-soft);
  }
  .prop {
    font-size: 12px;
  }
  .add {
    display: grid;
    place-items: center;
    min-height: 120px;
    color: var(--text-soft);
  }
</style>
