<script lang="ts">
  import { onDestroy, onMount, tick } from "svelte";
  import { writable, type Readable } from "svelte/store";
  import type { AwarenessState } from "@leyra/shared";
  import { createCollab, type CollabHandles } from "./collab";
  import type { ConnectionStatus } from "./y-transport";
  import BlockText from "./BlockText.svelte";
  import SlashMenu from "./SlashMenu.svelte";
  import FloatingToolbar from "./FloatingToolbar.svelte";
  import { rendererMap, isTextBlock, placeholderFor } from "./renderers";
  import { commands, type Command } from "./commands";
  import { detectShortcut } from "./parser";
  import { htmlToBlocks, textToBlocks } from "./clipboard";
  import { keymap, matchKey } from "./keymap";
  import { listOrdinals, isCaretOnFirstLine, isCaretOnLastLine } from "./model";
  import {
    changeBlockType,
    duplicateBlock,
    insertBlock,
    insertLink,
    mergeWithPrevious,
    moveBlock,
    moveBlockTo,
    removeBlock,
    setBlockText,
    splitBlock,
    toggleMark,
    toggleTodo,
    updateBlockProps,
    type Mark
  } from "./ops";
  import { createBlock, type BlockNode, type BlockProps } from "./schema";
  import type { ToolbarItem } from "./toolbar";

  export let docId: string;
  export let workspaceId = "";
  export let readOnly = false;
  export let onStatus: (status: ConnectionStatus) => void = () => {};
  export let onPeers: (peers: AwarenessState[]) => void = () => {};
  export let onMetaChanged: (reason?: string) => void = () => {};
  /** Exposed for tests/tools: the live collaboration handles. */
  export let collab: CollabHandles | null = null;

  const empty = writable<BlockNode[]>([]);
  let blocksStore: Readable<BlockNode[]> = empty;
  let syncedStore: Readable<boolean> = writable(false);
  let remoteReadOnly: Readable<boolean> = writable(false);
  let peersStore: Readable<AwarenessState[]> = writable([]);

  $: blocks = $blocksStore;
  $: locked = readOnly || $remoteReadOnly;
  $: ordinals = listOrdinals(blocks);
  $: peersByBlock = $peersStore.reduce((map, p) => {
    if (p.blockId) map.set(p.blockId, [...(map.get(p.blockId) ?? []), p]);
    return map;
  }, new Map<string, AwarenessState[]>());

  const refs: Record<string, BlockText> = {};
  let root: HTMLDivElement;
  let focusedId: string | null = null;
  let slash: { blockId: string; x: number; y: number; query: string } | null = null;
  let slashMenu: SlashMenu | null = null;
  let toolbar: { blockId: string; x: number; y: number; start: number; end: number } | null = null;
  let blockMenu: { blockId: string; x: number; y: number } | null = null;
  let dragFrom: number | null = null;
  let dropAt: number | null = null;
  let unsubStatus: (() => void) | null = null;
  let unsubPeers: (() => void) | null = null;

  onMount(async () => {
    collab = await createCollab({ docId, onMetaChanged: (reason) => onMetaChanged(reason) });
    blocksStore = collab.blocks;
    syncedStore = collab.synced;
    remoteReadOnly = collab.readOnly;
    peersStore = collab.peers;
    // Subscribed imperatively: parents pass inline callbacks, which must not retrigger reactivity.
    unsubStatus = collab.status.subscribe((s) => onStatus(s));
    unsubPeers = collab.peers.subscribe((p) => onPeers(p));
    document.addEventListener("selectionchange", onSelectionChange);
  });

  onDestroy(() => {
    unsubStatus?.();
    unsubPeers?.();
    collab?.destroy();
    if (typeof document !== "undefined") document.removeEventListener("selectionchange", onSelectionChange);
  });

  const apply = (next: BlockNode[]) => collab?.apply(next);
  const current = () => collab?.current() ?? blocks;
  const find = (id: string) => current().find((b) => b.id === id);
  const textOf = (b: BlockNode | undefined) => (typeof b?.props.text === "string" ? b.props.text : "");

  const focusBlock = async (id: string, start: number | "end" = "end", end?: number) => {
    await tick();
    const ref = refs[id];
    if (!ref) return;
    if (start === "end") ref.focusEnd();
    else ref.focusAt(start, end ?? start);
  };

  const caretRect = () => {
    const sel = document.getSelection();
    if (!sel || sel.rangeCount === 0) return null;
    const range = sel.getRangeAt(0);
    const rects = range.getClientRects();
    const rect = rects.length > 0 ? rects[0] : range.getBoundingClientRect();
    if (rect.width === 0 && rect.height === 0) {
      const el = (range.startContainer instanceof HTMLElement ? range.startContainer : range.startContainer.parentElement) as HTMLElement | null;
      return el?.getBoundingClientRect() ?? null;
    }
    return rect;
  };

  // ---- text changes / shortcuts ----
  const handleChange = async (block: BlockNode, raw: string) => {
    const previous = textOf(find(block.id));
    if (slash && slash.blockId === block.id) {
      if (/^\/\S*$/.test(raw)) slash = { ...slash, query: raw.slice(1) };
      else slash = null;
    } else if (!locked && !previous && /^\/\S*$/.test(raw)) {
      const rect = caretRect();
      if (rect) slash = { blockId: block.id, x: rect.left, y: rect.bottom + 6, query: raw.slice(1) };
    }
    if (block.type === "paragraph") {
      const match = detectShortcut(raw);
      if (match) {
        // Keep the caret where it was, minus the removed trigger characters.
        const caret = refs[block.id]?.getSelection().start ?? raw.length;
        const offset = Math.max(0, caret - (raw.length - match.text.length));
        if (match.type === "divider") {
          const next = changeBlockType(current(), block.id, "divider");
          const para = createBlock("paragraph");
          apply(insertBlock(next, para, block.id));
          await focusBlock(para.id, 0);
          return;
        }
        const next = changeBlockType(current(), block.id, match.type, match.props);
        apply(updateBlockProps(next, block.id, { text: match.text }));
        await focusBlock(block.id, offset);
        return;
      }
    }
    apply(setBlockText(current(), block.id, raw));
  };

  const pickCommand = async (command: Command) => {
    if (!slash) return;
    const id = slash.blockId;
    slash = null;
    const block = find(id);
    if (!block) return;
    const text = textOf(block).replace(/^\/\S*/, "");
    let next = changeBlockType(current(), id, command.blockType, command.props ?? {});
    if (isTextBlock(command.blockType)) next = updateBlockProps(next, id, { text });
    if (!isTextBlock(command.blockType)) {
      const para = createBlock("paragraph");
      next = insertBlock(next, para, id);
      apply(next);
      if (command.blockType === "divider") await focusBlock(para.id, 0);
      return;
    }
    apply(next);
    await focusBlock(id, text.length);
  };

  // ---- marks ----
  const applyMark = async (blockId: string, mark: Mark | "link", start: number, end: number) => {
    const block = find(blockId);
    if (!block || locked) return;
    const text = textOf(block);
    let result: { text: string; start: number; end: number };
    if (mark === "link") {
      const url = prompt("Link URL", "https://");
      if (!url || !/^(https?:\/\/|mailto:)/i.test(url)) return;
      result = insertLink(text, start, end, url);
    } else {
      if (start === end) return;
      result = toggleMark(text, start, end, mark);
    }
    apply(setBlockText(current(), blockId, result.text));
    await focusBlock(blockId, result.start, result.end);
  };

  const onToolbar = (id: ToolbarItem["id"]) => {
    if (!toolbar) return;
    void applyMark(toolbar.blockId, id, toolbar.start, toolbar.end);
  };

  const onSelectionChange = () => {
    const sel = document.getSelection();
    if (!sel || sel.rangeCount === 0 || sel.isCollapsed || locked) {
      toolbar = null;
      return;
    }
    const anchor = sel.anchorNode instanceof HTMLElement ? sel.anchorNode : sel.anchorNode?.parentElement;
    const row = anchor?.closest("[data-block-id]") as HTMLElement | null;
    if (!row || !root?.contains(row)) {
      toolbar = null;
      return;
    }
    const blockId = row.dataset.blockId!;
    const block = find(blockId);
    if (!block || block.type === "code") return;
    const range = refs[blockId]?.getSelection();
    const rect = sel.getRangeAt(0).getBoundingClientRect();
    if (!range || range.start === range.end) return;
    toolbar = { blockId, x: rect.left + rect.width / 2, y: rect.top, start: range.start, end: range.end };
  };

  // ---- keyboard model ----
  const handleKey = (block: BlockNode, event: KeyboardEvent, sel: { start: number; end: number }): boolean => {
    if (slash && slash.blockId === block.id && slashMenu?.handleKey(event)) return true;
    if (matchKey(event, keymap.undo)) {
      collab?.undo();
      return true;
    }
    if (matchKey(event, keymap.redo) || matchKey(event, keymap.redoAlt)) {
      collab?.redo();
      return true;
    }
    if (locked) return false;
    if (matchKey(event, keymap.bold)) return void applyMark(block.id, "bold", sel.start, sel.end), true;
    if (matchKey(event, keymap.italic)) return void applyMark(block.id, "italic", sel.start, sel.end), true;
    if (matchKey(event, keymap.code) && block.type !== "code") return void applyMark(block.id, "code", sel.start, sel.end), true;
    if (matchKey(event, keymap.strike)) return void applyMark(block.id, "strike", sel.start, sel.end), true;
    if (matchKey(event, keymap.link) && sel.start !== sel.end) return void applyMark(block.id, "link", sel.start, sel.end), true;
    if (matchKey(event, keymap.duplicate)) {
      apply(duplicateBlock(current(), block.id));
      return true;
    }
    if (matchKey(event, keymap.moveUp) || matchKey(event, keymap.moveDown)) {
      apply(moveBlock(current(), block.id, event.key === "ArrowUp" ? "up" : "down"));
      void focusBlock(block.id, sel.start);
      return true;
    }
    const text = textOf(block);
    const list = current();
    const idx = list.findIndex((b) => b.id === block.id);

    if (block.type === "code" && ((event.key === "Enter" && (event.metaKey || event.ctrlKey)) || event.key === "Escape")) {
      const para = createBlock("paragraph");
      apply(insertBlock(list, para, block.id));
      void focusBlock(para.id, 0);
      return true;
    }
    if (event.key === "Enter" && !event.shiftKey && block.type !== "code") {
      const stripped = sel.start !== sel.end ? setBlockText(list, block.id, text.slice(0, sel.start) + text.slice(sel.end)) : list;
      const { blocks: next, caret } = splitBlock(stripped, block.id, sel.start);
      apply(next);
      void focusBlock(caret.blockId, caret.offset);
      return true;
    }
    if (event.key === "Backspace" && sel.start === 0 && sel.end === 0) {
      if (block.type !== "paragraph") {
        apply(changeBlockType(list, block.id, "paragraph"));
        void focusBlock(block.id, 0);
        return true;
      }
      if (idx === 0) {
        if (!text && list.length > 1) {
          apply(removeBlock(list, block.id));
          void focusBlock(list[1].id, 0);
          return true;
        }
        return false;
      }
      const { blocks: next, caret } = mergeWithPrevious(list, block.id);
      apply(next);
      if (caret) void focusBlock(caret.blockId, caret.offset);
      return true;
    }
    if (event.key === "Delete" && sel.start === text.length && sel.end === text.length && idx < list.length - 1) {
      const { blocks: next } = mergeWithPrevious(list, list[idx + 1].id);
      apply(next);
      void focusBlock(block.id, text.length);
      return true;
    }
    const el = refs[block.id]?.element();
    if (event.key === "ArrowUp" && el && isCaretOnFirstLine(el) && idx > 0) {
      const prev = list.slice(0, idx).reverse().find((b) => isTextBlock(b.type));
      if (prev) {
        void focusBlock(prev.id, "end");
        return true;
      }
    }
    if (event.key === "ArrowDown" && el && isCaretOnLastLine(el) && idx < list.length - 1) {
      const nextText = list.slice(idx + 1).find((b) => isTextBlock(b.type));
      if (nextText) {
        void focusBlock(nextText.id, 0);
        return true;
      }
    }
    return false;
  };

  // ---- clipboard ----
  const handlePaste = (block: BlockNode, data: DataTransfer, sel: { start: number; end: number }): boolean => {
    if (block.type === "code" || locked) return false;
    const html = data.getData("text/html");
    const plain = data.getData("text/plain");
    const pasted = html ? htmlToBlocks(html) : plain.includes("\n") ? textToBlocks(plain) : [];
    if (pasted.length === 0) return false;
    if (pasted.length === 1 && pasted[0].type === "paragraph") {
      refs[block.id]?.replaceRange(sel.start, sel.end, textOf(pasted[0]));
      return true;
    }
    const text = textOf(block);
    const before = text.slice(0, sel.start);
    const after = text.slice(sel.end);
    let next = setBlockText(current(), block.id, before);
    let anchorId = block.id;
    let insertList = pasted;
    if (!before && block.type === "paragraph" && isTextBlock(pasted[0].type)) {
      next = changeBlockType(next, block.id, pasted[0].type, pasted[0].props);
      insertList = pasted.slice(1);
    }
    for (const b of insertList) {
      next = insertBlock(next, b, anchorId);
      anchorId = b.id;
    }
    const last = next.find((b) => b.id === anchorId)!;
    if (after) next = isTextBlock(last.type) ? setBlockText(next, last.id, textOf(last) + after) : insertBlock(next, createBlock("paragraph", { text: after }), anchorId);
    apply(next);
    void focusBlock(anchorId, "end");
    return true;
  };

  // ---- block chrome ----
  const addBelow = async (blockId: string | null) => {
    const para = createBlock("paragraph");
    apply(insertBlock(current(), para, blockId ?? undefined));
    await focusBlock(para.id, 0);
  };

  const turnInto = async (blockId: string, command: Command) => {
    blockMenu = null;
    apply(changeBlockType(current(), blockId, command.blockType, command.props ?? {}));
    if (isTextBlock(command.blockType)) await focusBlock(blockId, "end");
  };

  const openBlockMenu = (blockId: string, event: MouseEvent) => {
    const rect = (event.currentTarget as HTMLElement).getBoundingClientRect();
    blockMenu = { blockId, x: rect.left, y: rect.bottom + 4 };
  };

  const updateProps = (blockId: string, props: BlockProps) => apply(updateBlockProps(current(), blockId, props));
  const propsUpdater = (blockId: string) => (props: BlockProps) => updateProps(blockId, props);

  const onDragStart = (event: DragEvent, idx: number) => {
    dragFrom = idx;
    event.dataTransfer?.setData("application/x-leyra-block", String(idx));
    if (event.dataTransfer) event.dataTransfer.effectAllowed = "move";
  };
  const onDragOver = (event: DragEvent, idx: number) => {
    if (dragFrom === null) return;
    event.preventDefault();
    const rect = (event.currentTarget as HTMLElement).getBoundingClientRect();
    dropAt = event.clientY < rect.top + rect.height / 2 ? idx : idx + 1;
  };
  const onDrop = (event: DragEvent) => {
    event.preventDefault();
    if (dragFrom !== null && dropAt !== null) {
      const to = dropAt > dragFrom ? dropAt - 1 : dropAt;
      apply(moveBlockTo(current(), dragFrom, to));
    }
    dragFrom = null;
    dropAt = null;
  };

  const onTailClick = () => {
    if (locked) return;
    const list = current();
    const last = list[list.length - 1];
    if (last && last.type === "paragraph" && !textOf(last)) void focusBlock(last.id, 0);
    else void addBelow(last?.id ?? null);
  };

  const onFocusBlock = (block: BlockNode) => {
    focusedId = block.id;
    collab?.setPresence({ blockId: block.id, offset: refs[block.id]?.getSelection().start ?? 0 });
  };
  const onBlurBlock = (block: BlockNode) => {
    if (focusedId === block.id) focusedId = null;
    setTimeout(() => {
      if (!focusedId) collab?.setPresence({ blockId: null });
      if (slash?.blockId === block.id) slash = null;
    }, 150);
  };

  const onWindowMouseDown = (e: MouseEvent) => {
    const t = e.target as HTMLElement;
    if (blockMenu && !t.closest(".block-menu") && !t.closest(".handle")) blockMenu = null;
  };

  const TURN_INTO = commands.filter((c) => ["paragraph", "h1", "h2", "h3", "todo", "bulleted_list", "numbered_list", "quote", "code"].includes(c.id));
</script>

<svelte:window on:mousedown={onWindowMouseDown} on:scroll={() => (slash = null)} />

<div class="editor" bind:this={root} class:readonly={locked} data-testid="editor">
  {#if $syncedStore && blocks.length === 0}
    {#if !locked}
      <button class="start" on:click={() => addBelow(null)}>Click to start writing…</button>
    {:else}
      <p class="faint">This page is empty.</p>
    {/if}
  {:else if !$syncedStore && blocks.length === 0}
    <p class="faint loading">Loading…</p>
  {/if}

  {#each blocks as block, idx (block.id)}
    {@const peers = peersByBlock.get(block.id) ?? []}
    <div
      class="block-row type-{block.type}"
      class:drop-before={dropAt === idx && dragFrom !== null}
      class:drop-after={dropAt === idx + 1 && idx === blocks.length - 1 && dragFrom !== null}
      class:dragging={dragFrom === idx}
      data-block-id={block.id}
      on:dragover={(e) => onDragOver(e, idx)}
      on:drop={onDrop}
      role="group"
    >
      {#if !locked}
        <div class="gutter">
          <button class="gutter-btn" aria-label="Add block below" title="Add block below" on:click={() => addBelow(block.id)}>+</button>
          <button
            class="gutter-btn handle"
            draggable="true"
            aria-label="Drag to move or click for options"
            title="Drag to move · click for options"
            on:dragstart={(e) => onDragStart(e, idx)}
            on:dragend={() => ((dragFrom = null), (dropAt = null))}
            on:click={(e) => openBlockMenu(block.id, e)}>⋮⋮</button
          >
        </div>
      {/if}

      <div class="block-body">
        {#if isTextBlock(block.type)}
          {#if block.type === "bulleted_list"}
            <span class="marker bullet">•</span>
          {:else if block.type === "numbered_list"}
            <span class="marker number">{ordinals.get(block.id)}.</span>
          {:else if block.type === "todo"}
            <input
              class="marker checkbox"
              type="checkbox"
              checked={Boolean(block.props.done)}
              disabled={locked}
              aria-label="Done"
              on:change={() => apply(toggleTodo(current(), block.id))}
            />
          {/if}
          <div class="text-wrap" class:quote={block.type === "quote"} class:code={block.type === "code"}>
            {#if block.type === "code" && !locked}
              <input
                class="lang"
                value={String(block.props.language ?? "")}
                placeholder="language"
                aria-label="Code language"
                on:change={(e) => updateProps(block.id, { language: e.currentTarget.value.trim().slice(0, 20) })}
              />
            {/if}
            <BlockText
              bind:this={refs[block.id]}
              text={String(block.props.text ?? "")}
              readOnly={locked}
              multiline={block.type === "code"}
              plain={block.type === "code"}
              placeholder={placeholderFor(block.type, Number(block.props.level ?? 1))}
              className="t-{block.type} {block.type === 'heading' ? `h${block.props.level ?? 1}` : ''} {block.type === 'todo' && block.props.done ? 'done' : ''}"
              onChange={(raw) => handleChange(block, raw)}
              onKey={(e, sel) => handleKey(block, e, sel)}
              onPaste={(data, sel) => handlePaste(block, data, sel)}
              onFocus={() => onFocusBlock(block)}
              onBlur={() => onBlurBlock(block)}
              onSelect={(sel) => collab?.setPresence({ blockId: block.id, offset: sel.start })}
            />
          </div>
        {:else if rendererMap[block.type]}
          <svelte:component this={rendererMap[block.type]} props={block.props} {workspaceId} readOnly={locked} onUpdate={propsUpdater(block.id)} />
        {/if}
      </div>

      {#if peers.length > 0}
        <div class="peers">
          {#each peers as peer (peer.clientId)}
            <span class="peer" style="background:{peer.user.color}" title="{peer.user.name} is editing">{peer.user.name.slice(0, 12)}</span>
          {/each}
        </div>
      {/if}
    </div>
  {/each}

  {#if !locked && blocks.length > 0}
    <button class="tail" aria-label="Add a block at the end" on:click={onTailClick} />
  {/if}
</div>

{#if slash}
  <SlashMenu bind:this={slashMenu} query={slash.query} x={slash.x} y={slash.y} onPick={pickCommand} onClose={() => (slash = null)} />
{/if}

{#if toolbar && !slash}
  <FloatingToolbar x={toolbar.x} y={toolbar.y} onAction={onToolbar} />
{/if}

{#if blockMenu}
  {@const menuBlock = blockMenu.blockId}
  <div class="popover block-menu" style="left:{blockMenu.x}px; top:{blockMenu.y}px" role="menu">
    <div class="menu-label">Turn into</div>
    {#each TURN_INTO as command (command.id)}
      <button class="menu-item" role="menuitem" on:click={() => turnInto(menuBlock, command)}><span class="faint">{command.icon}</span> {command.label}</button>
    {/each}
    <div class="menu-label">Actions</div>
    <button class="menu-item" role="menuitem" on:click={() => ((blockMenu = null), apply(duplicateBlock(current(), menuBlock)))}>Duplicate</button>
    <button class="menu-item" role="menuitem" on:click={() => ((blockMenu = null), apply(moveBlock(current(), menuBlock, "up")))}>Move up</button>
    <button class="menu-item" role="menuitem" on:click={() => ((blockMenu = null), apply(moveBlock(current(), menuBlock, "down")))}>Move down</button>
    <button class="menu-item danger" role="menuitem" on:click={() => ((blockMenu = null), apply(removeBlock(current(), menuBlock)))}>Delete</button>
  </div>
{/if}

<style>
  .editor {
    position: relative;
    padding-bottom: 40px;
  }
  .start {
    border: none;
    background: transparent;
    color: var(--text-faint);
    padding: 4px 0;
    font-size: 16px;
  }
  .block-row {
    position: relative;
    display: flex;
    align-items: flex-start;
    margin: 1px 0;
    border-radius: 4px;
  }
  .block-row.dragging {
    opacity: 0.4;
  }
  .block-row.drop-before::before,
  .block-row.drop-after::after {
    content: "";
    position: absolute;
    left: 0;
    right: 0;
    height: 3px;
    background: var(--accent);
    opacity: 0.6;
    border-radius: 2px;
  }
  .block-row.drop-before::before {
    top: -2px;
  }
  .block-row.drop-after::after {
    bottom: -2px;
  }
  .gutter {
    position: absolute;
    left: -52px;
    top: 2px;
    display: flex;
    gap: 2px;
    opacity: 0;
    transition: opacity 0.1s;
  }
  .block-row:hover .gutter,
  .block-row:focus-within .gutter {
    opacity: 1;
  }
  .gutter-btn {
    width: 22px;
    height: 24px;
    border: none;
    background: transparent;
    color: var(--text-faint);
    border-radius: 4px;
    font-size: 14px;
    line-height: 1;
    padding: 0;
  }
  .gutter-btn:hover {
    background: var(--bg-hover);
    color: var(--text-soft);
  }
  .handle {
    cursor: grab;
    letter-spacing: -3px;
  }
  .block-body {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: flex-start;
    gap: 6px;
    padding: 3px 2px;
  }
  .marker {
    flex-shrink: 0;
    width: 22px;
    text-align: center;
    color: var(--text);
    user-select: none;
  }
  .marker.number {
    text-align: right;
    padding-right: 2px;
    width: 24px;
  }
  .marker.checkbox {
    width: 16px;
    height: 16px;
    margin: 4px 4px 0 3px;
  }
  .text-wrap {
    flex: 1;
    min-width: 0;
    display: flex;
    position: relative;
  }
  .text-wrap.quote {
    border-left: 3px solid var(--text);
    padding-left: 14px;
  }
  .text-wrap.code {
    background: var(--code-block);
    border-radius: 4px;
    padding: 28px 16px 14px;
    font-family: var(--mono);
    font-size: 13.5px;
    line-height: 1.6;
    tab-size: 2;
  }
  .lang {
    position: absolute;
    top: 6px;
    left: 12px;
    border: none;
    background: transparent;
    font-size: 12px;
    color: var(--text-soft);
    width: 120px;
    outline: none;
  }
  .block-body :global(.t-heading.h1) {
    font-size: 1.9em;
    font-weight: 700;
    line-height: 1.25;
    margin-top: 0.6em;
  }
  .block-body :global(.t-heading.h2) {
    font-size: 1.5em;
    font-weight: 650;
    line-height: 1.3;
    margin-top: 0.5em;
  }
  .block-body :global(.t-heading.h3) {
    font-size: 1.25em;
    font-weight: 600;
    margin-top: 0.4em;
  }
  .block-body :global(.t-todo.done) {
    text-decoration: line-through;
    color: var(--text-faint);
  }
  .peers {
    position: absolute;
    right: -8px;
    top: 2px;
    transform: translateX(100%);
    display: flex;
    gap: 4px;
  }
  .peer {
    color: white;
    font-size: 11px;
    border-radius: 4px;
    padding: 0 5px;
    line-height: 18px;
    white-space: nowrap;
  }
  .tail {
    display: block;
    width: 100%;
    height: 80px;
    border: none;
    background: transparent;
    cursor: text;
  }
  .block-menu {
    position: fixed;
    max-height: 70vh;
    overflow-y: auto;
  }
  :global(.slash),
  :global(.toolbar) {
    position: fixed !important;
  }
  .loading {
    padding: 4px 0;
  }
  @media (max-width: 800px) {
    .gutter {
      left: -26px;
    }
    .gutter-btn:first-child {
      display: none;
    }
    .peers {
      display: none;
    }
  }
</style>
