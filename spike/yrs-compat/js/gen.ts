/**
 * Phase 0 / part A: golden fixtures produced by the current TypeScript page-document code
 * (packages/shared/src/ydoc.ts + yjs). The Rust side (spike/yrs-compat) must decode every
 * fixture with yrs and read back exactly the same blocks.
 *
 *   bun spike/yrs-compat/js/gen.ts            -> spike/fixtures/*.json
 *
 * Fixture shape: { name, updates: base64[] (apply in order), expected: BlockNode[],
 *                  plaintext, stateVector (base64, after all updates), snapshot? }
 */
import * as Y from "yjs";
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import {
  appendBlocks,
  applyTextDiff,
  getBlocksArray,
  plaintextFromDoc,
  readBlocks,
  reconcileBlocks,
  toBase64,
  type BlockNode
} from "../../../packages/shared/src/index";

const OUT = join(import.meta.dir, "..", "..", "fixtures");
mkdirSync(OUT, { recursive: true });

let idCounter = 0;
const id = () => `00000000-0000-4000-8000-${String(++idCounter).padStart(12, "0")}`;
const block = (type: BlockNode["type"], props: BlockNode["props"] = {}): BlockNode => ({ id: id(), type, props, children: [] });

const newDoc = (clientID: number) => {
  const doc = new Y.Doc();
  doc.clientID = clientID;
  return doc;
};

const write = (name: string, doc: Y.Doc, updates: Uint8Array[], extra: Record<string, unknown> = {}) => {
  // Self-check: replaying the recorded updates in a fresh JS doc must give the same blocks.
  const replay = new Y.Doc();
  for (const u of updates) Y.applyUpdate(replay, u);
  const expected = readBlocks(doc);
  if (JSON.stringify(readBlocks(replay)) !== JSON.stringify(expected)) throw new Error(`${name}: replay mismatch`);
  const fixture = {
    name,
    updates: updates.map(toBase64),
    expected,
    plaintext: plaintextFromDoc(doc),
    stateVector: toBase64(Y.encodeStateVector(doc)),
    ...extra
  };
  writeFileSync(join(OUT, `${name}.json`), JSON.stringify(fixture, null, 2));
  console.log(`${name}: ${updates.length} update(s), ${expected.length} block(s), ${updates.reduce((n, u) => n + u.length, 0)} bytes`);
};

/** Records every update the doc emits from now on. */
const recorder = (doc: Y.Doc) => {
  const updates: Uint8Array[] = [];
  doc.on("update", (u: Uint8Array) => updates.push(u));
  return updates;
};

// 1. basic: every block type, props of every kind, a little unicode.
{
  const doc = newDoc(101);
  const updates = recorder(doc);
  appendBlocks(doc, [
    block("heading", { text: "Leyra spike", level: 1 }),
    block("paragraph", { text: "Plain **bold** _italic_ `code` ~~strike~~ [link](https://example.com)" }),
    block("bulleted_list", { text: "first bullet" }),
    block("numbered_list", { text: "first number" }),
    block("todo", { text: "write the spike", done: true }),
    block("todo", { text: "measure it", done: false }),
    block("quote", { text: "Measure before deciding." }),
    block("code", { text: "fn main() {\n    println!(\"hi\");\n}", language: "rust" }),
    block("divider"),
    block("embed", { url: "https://example.com/file.png", name: "file.png", mime: "image/png", fileId: id() }),
    block("database_view", { dbId: id(), viewId: id() }),
    block("paragraph", { text: "", nested: { a: 1, b: [true, null, 2.5, "x"] } })
  ]);
  write("basic", doc, updates);
}

// 2. edits: a page edited the way the editor does it (reconcileBlocks), one update per step.
{
  const doc = newDoc(202);
  const updates = recorder(doc);
  const a = block("paragraph", { text: "The quick brown fox" });
  const b = block("heading", { text: "Section", level: 2 });
  const c = block("todo", { text: "remove me", done: false });
  const d = block("paragraph", { text: "last" });
  appendBlocks(doc, [a, b, c, d]);
  const steps: BlockNode[][] = [
    // text edit in the middle
    [{ ...a, props: { text: "The quick red fox jumps" } }, b, c, d],
    // remove a block, insert a new one
    [{ ...a, props: { text: "The quick red fox jumps" } }, b, block("quote", { text: "new quote" }), d],
    // change type + props of an existing block
    [{ ...a, type: "heading", props: { text: "The quick red fox jumps", level: 3 } }, b, d],
    // move: d before b
    [{ ...a, type: "heading", props: { text: "The quick red fox jumps", level: 3 } }, d, b],
    // delete all text of a block, edit another
    [{ ...a, type: "heading", props: { text: "", level: 3 } }, { ...d, props: { text: "last edited" } }, b]
  ];
  for (const next of steps) reconcileBlocks(doc, next);
  write("edits", doc, updates);
}

// 3. concurrent: two replicas edit the same block at once, then exchange updates.
{
  const base = newDoc(301);
  const p = block("paragraph", { text: "shared text here" });
  const q = block("paragraph", { text: "second" });
  const r = block("paragraph", { text: "third" });
  appendBlocks(base, [p, q, r]);
  const baseUpdate = Y.encodeStateAsUpdate(base);

  const left = newDoc(302);
  const right = newDoc(303);
  Y.applyUpdate(left, baseUpdate);
  Y.applyUpdate(right, baseUpdate);
  const before = Y.encodeStateVector(left);

  // left: insert inside the shared block, append a block
  left.transact(() => {
    const t = getBlocksArray(left).get(0).get("text") as Y.Text;
    t.insert(6, "LEFT ");
  });
  appendBlocks(left, [block("paragraph", { text: "from left" })]);

  // right: delete a range in the same block, insert at its end, delete "third"
  right.transact(() => {
    const t = getBlocksArray(right).get(0).get("text") as Y.Text;
    t.delete(0, 7);
    t.insert(t.length, " RIGHT");
    getBlocksArray(right).delete(2, 1);
  });

  const leftUpdate = Y.encodeStateAsUpdate(left, before);
  const rightUpdate = Y.encodeStateAsUpdate(right, before);
  Y.applyUpdate(left, rightUpdate);
  Y.applyUpdate(right, leftUpdate);
  if (JSON.stringify(readBlocks(left)) !== JSON.stringify(readBlocks(right))) throw new Error("concurrent: replicas diverged");
  // Rust applies them in the other order (right before left) and must still match.
  write("concurrent", left, [baseUpdate, rightUpdate, leftUpdate], { baseStateVector: toBase64(before) });
}

// 4. unicode: Y.Text offsets are UTF-16 code units in Yjs; edits after astral chars catch offset bugs.
{
  const doc = newDoc(404);
  const updates = recorder(doc);
  const u = block("paragraph", { text: "emoji 👍🏽 then text" });
  const v = block("paragraph", { text: "Türkçe: ğüşıöç İ — 日本語のテキスト" });
  appendBlocks(doc, [u, v]);
  doc.transact(() => {
    const t = getBlocksArray(doc).get(0).get("text") as Y.Text;
    applyTextDiff(t, "emoji 👍🏽 and 🇹🇷 then more text");
  });
  doc.transact(() => {
    const t = getBlocksArray(doc).get(1).get("text") as Y.Text;
    applyTextDiff(t, "Türkçe: ğüşıöç İ — 日本語の新しいテキスト e\u0301");
  });
  write("unicode", doc, updates);
}

// 5. large: a 200-block page typed keystroke by keystroke (many tiny deltas, like page_updates rows).
const lorem = [
  "Leyra keeps **pages** and _databases_ in sync across devices.",
  "Each block is plain text; inline marks are `markdown` markers.",
  "Offline edits merge when the connection comes back.",
  "A [link](https://leyra.dev) and some ~~old~~ new words.",
  "Short line."
];
{
  const doc = newDoc(505);
  const updates = recorder(doc);
  const blocks: BlockNode[] = [];
  for (let i = 0; i < 200; i++) {
    const kind = i % 25 === 0 ? "heading" : i % 7 === 0 ? "todo" : i % 11 === 0 ? "bulleted_list" : "paragraph";
    const props: BlockNode["props"] = { text: `${i + 1}. ${lorem[i % lorem.length]}` };
    if (kind === "heading") props.level = 2;
    if (kind === "todo") props.done = i % 2 === 0;
    blocks.push(block(kind, props));
  }
  appendBlocks(doc, blocks);
  // 300 single-character keystrokes spread over a few blocks
  const typed = " typed live";
  for (let k = 0; k < 300; k++) {
    doc.transact(() => {
      const t = getBlocksArray(doc).get((k * 37) % 200).get("text") as Y.Text;
      t.insert(t.length, typed[k % typed.length]);
    });
  }
  write("large", doc, updates);
}

// 6. snapshot: the stored format ({state, seq, plaintext}) plus deltas written after it.
{
  const doc = newDoc(606);
  const deltas = recorder(doc);
  appendBlocks(doc, [block("heading", { text: "Snapshot", level: 1 }), block("paragraph", { text: "before snapshot" })]);
  const seq = deltas.length;
  const state = Y.encodeStateAsUpdate(doc);
  const snapshot = { state: toBase64(state), seq, plaintext: plaintextFromDoc(doc), updatedAt: "2026-12-18T00:00:00.000Z" };
  doc.transact(() => {
    const t = getBlocksArray(doc).get(1).get("text") as Y.Text;
    t.insert(t.length, " and after");
  });
  appendBlocks(doc, [block("paragraph", { text: "added after snapshot" })]);
  const after = deltas.slice(seq);
  // `updates` = what recovery applies: snapshot state, then the deltas with seq > snapshot.seq.
  write("snapshot", doc, [state, ...after], { snapshot });
}

console.log(`fixtures written to ${OUT}`);
