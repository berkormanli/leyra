<script lang="ts">
  import type { TreeNode } from "./workspace";

  export let nodes: TreeNode[] = [];
  export let workspaceId: string;
  export let activeId: string | null = null;
  export let depth = 0;
  export let canEdit = false;
  export let expanded: Record<string, boolean> = {};
  export let onAddChild: (parentId: string) => void = () => {};
  export let onArchive: (pageId: string) => void = () => {};
</script>

<ul class="tree" role={depth === 0 ? "tree" : "group"}>
  {#each nodes as node (node.page.id)}
    <li role="treeitem" aria-selected={activeId === node.page.id} aria-expanded={node.children.length ? Boolean(expanded[node.page.id]) : undefined}>
      <div class="row" class:active={activeId === node.page.id} style="padding-left:{6 + depth * 14}px">
        <button
          class="toggle"
          aria-label={expanded[node.page.id] ? "Collapse" : "Expand"}
          on:click={() => (expanded = { ...expanded, [node.page.id]: !expanded[node.page.id] })}
        >
          {#if node.children.length}{expanded[node.page.id] ? "▾" : "▸"}{:else}<span class="dot">•</span>{/if}
        </button>
        <a class="link" href="/w/{workspaceId}/p/{node.page.id}">
          <span class="icon">{node.page.icon ?? "📄"}</span>
          <span class="title">{node.page.title || "Untitled"}</span>
        </a>
        {#if canEdit}
          <span class="actions">
            <button class="act" title="Move to trash" aria-label="Move {node.page.title} to trash" on:click={() => onArchive(node.page.id)}>🗑</button>
            <button class="act" title="Add a page inside" aria-label="Add a page inside {node.page.title}" on:click={() => { expanded = { ...expanded, [node.page.id]: true }; onAddChild(node.page.id); }}>+</button>
          </span>
        {/if}
      </div>
      {#if node.children.length && expanded[node.page.id]}
        <svelte:self nodes={node.children} {workspaceId} {activeId} depth={depth + 1} {canEdit} bind:expanded {onAddChild} {onArchive} />
      {/if}
    </li>
  {/each}
</ul>

<style>
  .tree {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 2px;
    border-radius: 4px;
    min-height: 28px;
    padding-right: 4px;
  }
  .row:hover {
    background: var(--bg-hover);
  }
  .row.active {
    background: var(--bg-active);
    font-weight: 500;
  }
  .toggle {
    width: 20px;
    height: 20px;
    border: none;
    background: transparent;
    color: var(--text-faint);
    font-size: 11px;
    padding: 0;
    flex-shrink: 0;
  }
  .dot {
    font-size: 10px;
  }
  .link {
    flex: 1;
    min-width: 0;
    display: flex;
    gap: 6px;
    align-items: center;
    text-decoration: none;
    font-size: 14px;
    color: var(--text-soft);
  }
  .row.active .link {
    color: var(--text);
  }
  .title {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .icon {
    width: 18px;
    text-align: center;
    flex-shrink: 0;
  }
  .actions {
    display: none;
    gap: 2px;
  }
  .row:hover .actions {
    display: inline-flex;
  }
  .act {
    border: none;
    background: transparent;
    width: 22px;
    height: 22px;
    border-radius: 4px;
    font-size: 12px;
    color: var(--text-soft);
    padding: 0;
  }
  .act:hover {
    background: var(--bg-active);
  }
</style>
