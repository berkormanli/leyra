<script lang="ts">
  import { toolbarItems, type ToolbarItem } from "./toolbar";
  import { shortcutLabel } from "./keymap";

  export let x = 0;
  export let y = 0;
  export let onAction: (id: ToolbarItem["id"]) => void;
</script>

<div class="popover toolbar" style="left:{x}px; top:{y}px" role="toolbar" aria-label="Formatting">
  {#each toolbarItems as item (item.id)}
    <button
      class="tool tool-{item.id}"
      title="{item.title} ({shortcutLabel(item.shortcut)})"
      aria-label={item.title}
      on:mousedown|preventDefault={() => onAction(item.id)}>{item.label}</button
    >
  {/each}
</div>

<style>
  .toolbar {
    display: flex;
    gap: 2px;
    min-width: 0;
    padding: 3px;
    transform: translate(-50%, calc(-100% - 8px));
  }
  .tool {
    border: none;
    background: transparent;
    border-radius: 4px;
    min-width: 28px;
    height: 28px;
    font-size: 14px;
  }
  .tool:hover {
    background: var(--bg-hover);
  }
  .tool-bold {
    font-weight: 700;
  }
  .tool-italic {
    font-style: italic;
    font-family: Georgia, serif;
  }
  .tool-strike {
    text-decoration: line-through;
  }
  .tool-code {
    font-family: var(--mono);
    font-size: 12px;
  }
</style>
