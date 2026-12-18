<script lang="ts">
  import { filterCommands, type Command } from "./commands";

  export let query = "";
  export let x = 0;
  export let y = 0;
  export let onPick: (command: Command) => void;
  export let onClose: () => void;

  let active = 0;
  $: items = filterCommands(query);
  $: if (active >= items.length) active = Math.max(0, items.length - 1);

  /** Keyboard navigation forwarded from the focused block. Returns true when handled. */
  export const handleKey = (event: KeyboardEvent): boolean => {
    if (event.key === "ArrowDown") {
      active = (active + 1) % Math.max(1, items.length);
      return true;
    }
    if (event.key === "ArrowUp") {
      active = (active - 1 + items.length) % Math.max(1, items.length);
      return true;
    }
    if (event.key === "Enter" || event.key === "Tab") {
      if (items[active]) onPick(items[active]);
      else onClose();
      return true;
    }
    if (event.key === "Escape") {
      onClose();
      return true;
    }
    return false;
  };
</script>

<div class="popover slash" style="left:{x}px; top:{y}px" role="listbox" aria-label="Insert block">
  <div class="menu-label">Blocks</div>
  {#each items as item, i (item.id)}
    <button
      class="menu-item"
      class:active={i === active}
      role="option"
      aria-selected={i === active}
      on:mousedown|preventDefault={() => onPick(item)}
      on:mouseenter={() => (active = i)}
    >
      <span class="icon">{item.icon}</span>
      <span class="text">
        <span class="label">{item.label}</span>
        <span class="desc">{item.description}</span>
      </span>
    </button>
  {:else}
    <div class="empty">No matching blocks</div>
  {/each}
</div>

<style>
  .slash {
    width: 260px;
    max-height: 320px;
    overflow-y: auto;
  }
  .icon {
    width: 32px;
    height: 32px;
    display: grid;
    place-items: center;
    border: 1px solid var(--border);
    border-radius: 4px;
    font-size: 13px;
    font-weight: 600;
    flex-shrink: 0;
    background: var(--bg);
  }
  .text {
    display: flex;
    flex-direction: column;
    line-height: 1.25;
  }
  .label {
    font-size: 14px;
  }
  .desc {
    font-size: 12px;
    color: var(--text-soft);
  }
  .empty {
    padding: 8px;
    color: var(--text-soft);
    font-size: 13px;
  }
</style>
