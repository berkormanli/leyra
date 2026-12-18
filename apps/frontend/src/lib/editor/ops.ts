import { createBlock, TEXT_BLOCK_TYPES, type BlockNode, type BlockProps, type BlockType } from "./schema";

/**
 * Pure block transforms (§6 Operations/transforms: insert, split, merge, move, toggle mark).
 * The editor computes the next block list with these and the Yjs binding reconciles it into the CRDT.
 */

export const insertBlock = (blocks: BlockNode[], block: BlockNode, afterId?: string | null): BlockNode[] => {
  if (afterId === undefined) return [...blocks, block];
  if (afterId === null) return [block, ...blocks];
  const idx = blocks.findIndex((b) => b.id === afterId);
  if (idx === -1) return [...blocks, block];
  const next = [...blocks];
  next.splice(idx + 1, 0, block);
  return next;
};

export const removeBlock = (blocks: BlockNode[], id: string): BlockNode[] => blocks.filter((b) => b.id !== id);

export const updateBlockProps = (blocks: BlockNode[], id: string, props: Partial<BlockProps>): BlockNode[] =>
  blocks.map((b) => (b.id === id ? { ...b, props: { ...b.props, ...props } } : b));

export const setBlockText = (blocks: BlockNode[], id: string, text: string): BlockNode[] => updateBlockProps(blocks, id, { text });

/** Changes a block's type, keeping its text where both types carry text. */
export const changeBlockType = (blocks: BlockNode[], id: string, type: BlockType, extra: Partial<BlockProps> = {}): BlockNode[] =>
  blocks.map((b) => {
    if (b.id !== id) return b;
    const text = typeof b.props.text === "string" ? b.props.text : "";
    const props: BlockProps = TEXT_BLOCK_TYPES.has(type) ? { text } : {};
    if (type === "heading") props.level = 1;
    if (type === "todo") props.done = false;
    return { ...b, type, props: { ...props, ...extra } };
  });

export const insertDivider = (blocks: BlockNode[], afterId?: string): BlockNode[] => insertBlock(blocks, createBlock("divider"), afterId);

export const insertEmbed = (blocks: BlockNode[], url: string, afterId?: string): BlockNode[] => insertBlock(blocks, createBlock("embed", { url }), afterId);

export const toggleTodo = (blocks: BlockNode[], id: string): BlockNode[] =>
  blocks.map((b) => (b.id === id ? { ...b, props: { ...b.props, done: !b.props.done } } : b));

export const duplicateBlock = (blocks: BlockNode[], id: string): BlockNode[] => {
  const idx = blocks.findIndex((b) => b.id === id);
  if (idx === -1) return blocks;
  const clone: BlockNode = { ...blocks[idx], id: crypto.randomUUID(), props: { ...blocks[idx].props } };
  const next = [...blocks];
  next.splice(idx + 1, 0, clone);
  return next;
};

export const moveBlock = (blocks: BlockNode[], id: string, direction: "up" | "down"): BlockNode[] => {
  const idx = blocks.findIndex((b) => b.id === id);
  if (idx === -1) return blocks;
  const target = direction === "up" ? idx - 1 : idx + 1;
  if (target < 0 || target >= blocks.length) return blocks;
  return moveBlockTo(blocks, idx, target);
};

export const moveBlockTo = (blocks: BlockNode[], from: number, to: number): BlockNode[] => {
  if (from === to || from < 0 || from >= blocks.length) return blocks;
  const next = [...blocks];
  const [moved] = next.splice(from, 1);
  next.splice(Math.max(0, Math.min(to, next.length)), 0, moved);
  return next;
};

/** Types that continue onto the next line when Enter is pressed. */
const CONTINUING: ReadonlySet<BlockType> = new Set(["bulleted_list", "numbered_list", "todo"]);

export interface CaretTarget {
  blockId: string;
  offset: number;
}

/**
 * Splits a text block at `offset`. List-like blocks continue their type; an empty list item
 * turns back into a paragraph instead (like most editors).
 */
export const splitBlock = (blocks: BlockNode[], id: string, offset: number): { blocks: BlockNode[]; caret: CaretTarget } => {
  const idx = blocks.findIndex((b) => b.id === id);
  if (idx === -1) return { blocks, caret: { blockId: id, offset } };
  const block = blocks[idx];
  const text = typeof block.props.text === "string" ? block.props.text : "";
  if (CONTINUING.has(block.type) && text.length === 0) {
    return { blocks: changeBlockType(blocks, id, "paragraph"), caret: { blockId: id, offset: 0 } };
  }
  const before = text.slice(0, offset);
  const after = text.slice(offset);
  const nextType: BlockType = CONTINUING.has(block.type) ? block.type : "paragraph";
  const created = createBlock(nextType, { text: after, ...(nextType === "todo" ? { done: false } : {}) });
  const next = [...blocks];
  next[idx] = { ...block, props: { ...block.props, text: before } };
  next.splice(idx + 1, 0, created);
  return { blocks: next, caret: { blockId: created.id, offset: 0 } };
};

/**
 * Merges a block into the previous text block (Backspace at offset 0). Non-text predecessors
 * (divider, embed) are removed instead.
 */
export const mergeWithPrevious = (blocks: BlockNode[], id: string): { blocks: BlockNode[]; caret: CaretTarget | null } => {
  const idx = blocks.findIndex((b) => b.id === id);
  if (idx <= 0) return { blocks, caret: null };
  const block = blocks[idx];
  const prev = blocks[idx - 1];
  if (!TEXT_BLOCK_TYPES.has(prev.type)) {
    return { blocks: removeBlock(blocks, prev.id), caret: { blockId: id, offset: 0 } };
  }
  const prevText = typeof prev.props.text === "string" ? prev.props.text : "";
  const text = typeof block.props.text === "string" ? block.props.text : "";
  const next = [...blocks];
  next[idx - 1] = { ...prev, props: { ...prev.props, text: prevText + text } };
  next.splice(idx, 1);
  return { blocks: next, caret: { blockId: prev.id, offset: prevText.length } };
};

export const MARKS = {
  bold: "**",
  italic: "_",
  code: "`",
  strike: "~~"
} as const;
export type Mark = keyof typeof MARKS;

/**
 * Toggles an inline mark around [start, end) using markdown-style markers stored in the text.
 * Returns the new text and the selection covering the same characters.
 */
export const toggleMark = (text: string, start: number, end: number, mark: Mark): { text: string; start: number; end: number } => {
  const marker = MARKS[mark];
  const from = Math.max(0, Math.min(start, end));
  const to = Math.min(text.length, Math.max(start, end));
  const m = marker.length;
  // Already wrapped just outside the selection → unwrap.
  if (from >= m && text.slice(from - m, from) === marker && text.slice(to, to + m) === marker) {
    return { text: text.slice(0, from - m) + text.slice(from, to) + text.slice(to + m), start: from - m, end: to - m };
  }
  // Selection itself includes the markers → unwrap.
  const selected = text.slice(from, to);
  if (selected.length >= 2 * m && selected.startsWith(marker) && selected.endsWith(marker)) {
    return { text: text.slice(0, from) + selected.slice(m, -m) + text.slice(to), start: from, end: to - 2 * m };
  }
  return { text: text.slice(0, from) + marker + selected + marker + text.slice(to), start: from + m, end: to + m };
};

export const insertLink = (text: string, start: number, end: number, url: string): { text: string; start: number; end: number } => {
  const from = Math.min(start, end);
  const to = Math.max(start, end);
  const label = text.slice(from, to) || url;
  const snippet = `[${label}](${url})`;
  return { text: text.slice(0, from) + snippet + text.slice(to), start: from, end: from + snippet.length };
};
