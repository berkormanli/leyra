import * as Y from "yjs";
import { TEXT_BLOCK_TYPES, isBlockType, type BlockNode, type BlockProps } from "./blocks";

/**
 * Page document layout (TECHNICAL_SOURCE_OF_TRUTH.md §5):
 *   doc.getArray("blocks") -> Y.Map { id: string, type: string, text: Y.Text, props: object }
 * `props` never contains `text`; the text lives in the Y.Text so concurrent edits merge per character.
 */
export const BLOCKS_KEY = "blocks";
export const META_KEY = "meta";

export type YBlock = Y.Map<unknown>;

export const getBlocksArray = (doc: Y.Doc): Y.Array<YBlock> => doc.getArray<YBlock>(BLOCKS_KEY);

const stripText = (props: BlockProps): Record<string, unknown> => {
  const { text: _text, ...rest } = props;
  void _text;
  return rest;
};

export const createYBlock = (block: BlockNode): YBlock => {
  const map = new Y.Map<unknown>();
  map.set("id", block.id);
  map.set("type", block.type);
  const text = new Y.Text();
  const initial = typeof block.props.text === "string" ? block.props.text : "";
  if (initial) text.insert(0, initial);
  map.set("text", text);
  map.set("props", stripText(block.props));
  return map;
};

export const yBlockToNode = (map: YBlock): BlockNode => {
  const type = map.get("type");
  const resolvedType = isBlockType(type) ? type : "paragraph";
  const props = { ...((map.get("props") as Record<string, unknown> | undefined) ?? {}) } as BlockProps;
  const text = map.get("text");
  if (TEXT_BLOCK_TYPES.has(resolvedType)) {
    props.text = text instanceof Y.Text ? text.toString() : "";
  }
  return {
    id: String(map.get("id") ?? ""),
    type: resolvedType,
    props,
    children: []
  };
};

export const readBlocks = (doc: Y.Doc): BlockNode[] => getBlocksArray(doc).toArray().map(yBlockToNode);

/** Applies the minimal insert/delete needed to turn `ytext` into `next` (common prefix/suffix diff). */
export const applyTextDiff = (ytext: Y.Text, next: string): void => {
  const current = ytext.toString();
  if (current === next) return;
  let start = 0;
  const maxStart = Math.min(current.length, next.length);
  while (start < maxStart && current.charCodeAt(start) === next.charCodeAt(start)) start++;
  let endCurrent = current.length;
  let endNext = next.length;
  while (endCurrent > start && endNext > start && current.charCodeAt(endCurrent - 1) === next.charCodeAt(endNext - 1)) {
    endCurrent--;
    endNext--;
  }
  if (endCurrent > start) ytext.delete(start, endCurrent - start);
  if (endNext > start) ytext.insert(start, next.slice(start, endNext));
};

const sameProps = (a: unknown, b: unknown) => JSON.stringify(a ?? {}) === JSON.stringify(b ?? {});

const updateYBlock = (map: YBlock, block: BlockNode) => {
  if (map.get("type") !== block.type) map.set("type", block.type);
  const nextProps = stripText(block.props);
  if (!sameProps(map.get("props"), nextProps)) map.set("props", nextProps);
  let text = map.get("text");
  if (!(text instanceof Y.Text)) {
    text = new Y.Text();
    map.set("text", text);
  }
  applyTextDiff(text as Y.Text, typeof block.props.text === "string" ? block.props.text : "");
};

/**
 * Reconciles the Yjs block array with `next` using block ids:
 * removed ids are deleted, new ids inserted, existing ones updated in place (text via diff).
 * Moved blocks are re-created at their new position.
 */
export const reconcileBlocks = (doc: Y.Doc, next: BlockNode[], origin: unknown = null): void => {
  const yblocks = getBlocksArray(doc);
  doc.transact(() => {
    const nextIds = new Set(next.map((b) => b.id));
    for (let i = yblocks.length - 1; i >= 0; i--) {
      const id = yblocks.get(i).get("id") as string;
      if (!nextIds.has(id)) yblocks.delete(i, 1);
    }
    for (let i = 0; i < next.length; i++) {
      const block = next[i];
      if (i < yblocks.length && yblocks.get(i).get("id") === block.id) {
        updateYBlock(yblocks.get(i), block);
        continue;
      }
      let existingIdx = -1;
      for (let j = i + 1; j < yblocks.length; j++) {
        if (yblocks.get(j).get("id") === block.id) {
          existingIdx = j;
          break;
        }
      }
      if (existingIdx !== -1) yblocks.delete(existingIdx, 1);
      yblocks.insert(i, [createYBlock(block)]);
    }
    if (yblocks.length > next.length) yblocks.delete(next.length, yblocks.length - next.length);
  }, origin);
};

export const appendBlocks = (doc: Y.Doc, blocks: BlockNode[], origin: unknown = null): void => {
  const yblocks = getBlocksArray(doc);
  doc.transact(() => {
    yblocks.push(blocks.map(createYBlock));
  }, origin);
};

export const createDocFromBlocks = (blocks: BlockNode[]): Y.Doc => {
  const doc = new Y.Doc();
  appendBlocks(doc, blocks);
  return doc;
};

/** Plaintext projection used for search indexing. */
export const plaintextFromBlocks = (blocks: BlockNode[]): string =>
  blocks
    .map((b) => (typeof b.props.text === "string" ? b.props.text : b.type === "embed" ? String(b.props.url ?? b.props.name ?? "") : ""))
    .filter(Boolean)
    .join("\n");

export const plaintextFromDoc = (doc: Y.Doc): string => plaintextFromBlocks(readBlocks(doc));

/** Builds a Yjs update that replaces the content of a document with `blocks` (used for restores/REST writes). */
export const buildReplaceUpdate = (currentState: Uint8Array | null, blocks: BlockNode[]): Uint8Array => {
  const doc = new Y.Doc();
  if (currentState && currentState.length > 0) Y.applyUpdate(doc, currentState);
  const before = Y.encodeStateVector(doc);
  reconcileBlocks(doc, blocks);
  const update = Y.encodeStateAsUpdate(doc, before);
  doc.destroy();
  return update;
};

/** Builds a Yjs update appending `blocks` after the current content. */
export const buildAppendUpdate = (currentState: Uint8Array | null, blocks: BlockNode[]): Uint8Array => {
  const doc = new Y.Doc();
  if (currentState && currentState.length > 0) Y.applyUpdate(doc, currentState);
  const before = Y.encodeStateVector(doc);
  appendBlocks(doc, blocks);
  const update = Y.encodeStateAsUpdate(doc, before);
  doc.destroy();
  return update;
};
