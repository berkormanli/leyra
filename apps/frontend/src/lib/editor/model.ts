import type { BlockNode } from "./schema";

export interface EditorState {
  blocks: BlockNode[];
  focusedId: string | null;
}

export const createInitialState = (): EditorState => ({ blocks: [], focusedId: null });

/** Ordinal for numbered list items: counts consecutive numbered blocks. */
export const listOrdinals = (blocks: BlockNode[]): Map<string, number> => {
  const out = new Map<string, number>();
  let n = 0;
  for (const b of blocks) {
    if (b.type === "numbered_list") out.set(b.id, ++n);
    else n = 0;
  }
  return out;
};

/** Caret offset (in characters) inside a plain-text contenteditable element. */
export const getCaretOffset = (el: HTMLElement): { start: number; end: number } | null => {
  const sel = el.ownerDocument.getSelection();
  if (!sel || sel.rangeCount === 0) return null;
  const range = sel.getRangeAt(0);
  if (!el.contains(range.startContainer)) return null;
  const pre = range.cloneRange();
  pre.selectNodeContents(el);
  pre.setEnd(range.startContainer, range.startOffset);
  const start = pre.toString().length;
  pre.setEnd(range.endContainer, range.endOffset);
  return { start, end: pre.toString().length };
};

/** Places the caret (or a selection) at character offsets inside a plain-text contenteditable. */
export const setCaretOffset = (el: HTMLElement, start: number, end = start) => {
  const doc = el.ownerDocument;
  const range = doc.createRange();
  const walker = doc.createTreeWalker(el, NodeFilter.SHOW_TEXT);
  let pos = 0;
  let startSet = false;
  let node: Node | null;
  let last: Node | null = null;
  while ((node = walker.nextNode())) {
    last = node;
    const len = node.textContent?.length ?? 0;
    if (!startSet && start <= pos + len) {
      range.setStart(node, Math.max(0, start - pos));
      startSet = true;
    }
    if (startSet && end <= pos + len) {
      range.setEnd(node, Math.max(0, end - pos));
      break;
    }
    pos += len;
  }
  if (!startSet) {
    if (last) range.setStart(last, last.textContent?.length ?? 0);
    else range.setStart(el, 0);
    range.collapse(true);
  } else if (range.collapsed && end > start && last) {
    range.setEnd(last, last.textContent?.length ?? 0);
  }
  const sel = doc.getSelection();
  sel?.removeAllRanges();
  sel?.addRange(range);
};

export const isCaretOnFirstLine = (el: HTMLElement) => {
  const sel = el.ownerDocument.getSelection();
  if (!sel || sel.rangeCount === 0) return true;
  const rect = sel.getRangeAt(0).getBoundingClientRect();
  const box = el.getBoundingClientRect();
  return rect.height === 0 || rect.top - box.top < 18;
};

export const isCaretOnLastLine = (el: HTMLElement) => {
  const sel = el.ownerDocument.getSelection();
  if (!sel || sel.rangeCount === 0) return true;
  const rect = sel.getRangeAt(0).getBoundingClientRect();
  const box = el.getBoundingClientRect();
  return rect.height === 0 || box.bottom - rect.bottom < 18;
};
