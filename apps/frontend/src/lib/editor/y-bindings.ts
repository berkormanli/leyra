import * as Y from "yjs";
import { readable, type Readable } from "svelte/store";
import { getBlocksArray, readBlocks, reconcileBlocks, type BlockNode } from "@leyra/shared";

/** Yjs binding layer (§2 State management): exposes a doc's blocks as a store and applies edits. */
export interface YBindingConfig {
  doc: Y.Doc;
  origin?: unknown;
}

export const bindEditorToYDoc = (config: YBindingConfig) => {
  const { doc, origin = null } = config;
  const blocks: Readable<BlockNode[]> = readable(readBlocks(doc), (set) => {
    const array = getBlocksArray(doc);
    const observer = () => set(readBlocks(doc));
    array.observeDeep(observer);
    return () => array.unobserveDeep(observer);
  });
  return {
    blocks,
    apply: (next: BlockNode[]) => reconcileBlocks(doc, next, origin),
    read: () => readBlocks(doc)
  };
};
