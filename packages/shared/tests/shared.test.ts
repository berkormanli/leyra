import { describe, it, expect } from "bun:test";
import * as Y from "yjs";
import {
  applyTextDiff,
  applyView,
  blocksToMarkdown,
  buildAppendUpdate,
  buildReplaceUpdate,
  coercePropertyValue,
  createBlock,
  createDocFromBlocks,
  fromBase64,
  groupEntries,
  hasRole,
  markdownToBlocks,
  normalizeBlock,
  parseClientMessage,
  parseDocId,
  plaintextFromDoc,
  readBlocks,
  reconcileBlocks,
  toBase64,
  validateBlock,
  valueForGroup,
  type DbEntry,
  type DbProperty
} from "../src";

describe("blocks", () => {
  it("validates props per type", () => {
    expect(validateBlock(createBlock("heading", { text: "Hi", level: 2 })).ok).toBe(true);
    expect(validateBlock({ id: "x", type: "heading", props: { level: 9 } }).ok).toBe(false);
    expect(validateBlock({ id: "x", type: "todo", props: { done: "yes" } }).ok).toBe(false);
    expect(validateBlock({ id: "x", type: "nope", props: {} }).ok).toBe(false);
  });

  it("normalizes unknown input", () => {
    const block = normalizeBlock({ type: "heading", props: { text: "T", level: 7, junk: 1 } });
    expect(block.props).toEqual({ text: "T", level: 3 });
    expect(normalizeBlock({ type: "weird" }).type).toBe("paragraph");
  });
});

describe("ydoc", () => {
  it("diffs text minimally and merges concurrent edits", () => {
    const a = new Y.Doc();
    const b = new Y.Doc();
    const ta = a.getText("t");
    ta.insert(0, "hello world");
    Y.applyUpdate(b, Y.encodeStateAsUpdate(a));
    applyTextDiff(ta, "hello brave world");
    applyTextDiff(b.getText("t"), "hello world!");
    Y.applyUpdate(a, Y.encodeStateAsUpdate(b));
    Y.applyUpdate(b, Y.encodeStateAsUpdate(a));
    expect(ta.toString()).toBe("hello brave world!");
    expect(b.getText("t").toString()).toBe("hello brave world!");
  });

  it("reconciles insert/update/move/delete by id", () => {
    const one = createBlock("paragraph", { text: "one" });
    const two = createBlock("todo", { text: "two", done: false });
    const three = createBlock("heading", { text: "three", level: 1 });
    const doc = createDocFromBlocks([one, two, three]);
    const next = [
      { ...three },
      { ...one, props: { text: "one!" } },
      createBlock("quote", { text: "new" })
    ];
    reconcileBlocks(doc, next);
    const blocks = readBlocks(doc);
    expect(blocks.map((b) => b.props.text)).toEqual(["three", "one!", "new"]);
    expect(blocks[0].id).toBe(three.id);
    expect(plaintextFromDoc(doc)).toBe("three\none!\nnew");
  });

  it("builds replace and append updates against stored state", () => {
    const doc = createDocFromBlocks([createBlock("paragraph", { text: "a" })]);
    const state = Y.encodeStateAsUpdate(doc);
    const appended = buildAppendUpdate(state, [createBlock("paragraph", { text: "b" })]);
    Y.applyUpdate(doc, appended);
    expect(readBlocks(doc).map((b) => b.props.text)).toEqual(["a", "b"]);
    const replaced = buildReplaceUpdate(Y.encodeStateAsUpdate(doc), [createBlock("heading", { text: "only", level: 1 })]);
    Y.applyUpdate(doc, replaced);
    expect(readBlocks(doc).map((b) => b.type)).toEqual(["heading"]);
  });
});

describe("markdown", () => {
  it("round-trips common blocks", () => {
    const md = ["# Title", "Some text", "- bullet", "1. first", "2. second", "[x] done", "[ ] open", "> quote", "```ts", "const a = 1;", "```", "---", "https://example.com"].join("\n");
    const blocks = markdownToBlocks(md);
    expect(blocks.map((b) => b.type)).toEqual([
      "heading",
      "paragraph",
      "bulleted_list",
      "numbered_list",
      "numbered_list",
      "todo",
      "todo",
      "quote",
      "code",
      "divider",
      "embed"
    ]);
    expect(blocksToMarkdown(blocks)).toBe(md);
  });
});

describe("protocol", () => {
  it("base64 round-trips binary", () => {
    for (const len of [0, 1, 2, 3, 4, 255, 1000]) {
      const bytes = new Uint8Array(len).map((_, i) => (i * 37) % 256);
      const encoded = toBase64(bytes);
      expect(encoded).toBe(Buffer.from(bytes).toString("base64"));
      expect(Array.from(fromBase64(encoded))).toEqual(Array.from(bytes));
    }
  });

  it("parses doc ids and client messages", () => {
    const id = "6f1c1c7e-58d7-4c41-9a39-0b9d3c2a8d10";
    expect(parseDocId(`page:${id}`)).toEqual({ kind: "page", id, room: `page:${id}` });
    expect(parseDocId(id)?.kind).toBe("page");
    expect(parseDocId(`view-${id}`)?.kind).toBe("view");
    expect(parseDocId("db:not-a-uuid")).toBeNull();
    expect(parseClientMessage('{"type":"ping"}')).toEqual({ type: "ping" });
    expect(parseClientMessage('{"type":"sync"}')).toBeNull();
    expect(parseClientMessage("garbage")).toBeNull();
  });
});

describe("database engine", () => {
  const status: DbProperty = {
    id: "p-status",
    name: "Status",
    type: "select",
    config: { options: [{ id: "o-todo", name: "Todo" }, { id: "o-doing", name: "Doing" }, { id: "o-done", name: "Done" }] }
  };
  const points: DbProperty = { id: "p-points", name: "Points", type: "number", config: {} };
  const shipped: DbProperty = { id: "p-shipped", name: "Shipped", type: "checkbox", config: {} };
  const props = [status, points, shipped];
  const entries: DbEntry[] = [
    { id: "1", title: "Alpha", values: { "p-status": "o-done", "p-points": 3, "p-shipped": true } },
    { id: "2", title: "Beta", values: { "p-status": "o-todo", "p-points": 8 } },
    { id: "3", title: "Gamma", values: { "p-points": 1 } },
    { id: "4", title: "Delta", values: { "p-status": "o-doing", "p-points": 5 } }
  ];

  it("coerces values by type", () => {
    expect(coercePropertyValue(status, "doing")).toEqual({ ok: true, value: "o-doing" });
    expect(coercePropertyValue(status, "nope").ok).toBe(false);
    expect(coercePropertyValue(points, "4.5")).toEqual({ ok: true, value: 4.5 });
    expect(coercePropertyValue(points, "x").ok).toBe(false);
    expect(coercePropertyValue({ name: "D", type: "date", config: {} }, "2024-02-30T00:00:00Z").ok).toBe(true);
    expect(coercePropertyValue({ name: "D", type: "date", config: {} }, "tomorrow").ok).toBe(false);
    expect(coercePropertyValue({ name: "U", type: "url", config: {} }, "javascript:alert(1)").ok).toBe(false);
    expect(coercePropertyValue(shipped, null)).toEqual({ ok: true, value: false });
  });

  it("filters and sorts", () => {
    const sorted = applyView(entries, props, { sorts: [{ propertyId: "p-points", direction: "desc" }] });
    expect(sorted.map((e) => e.id)).toEqual(["2", "4", "1", "3"]);
    const bySelectOrder = applyView(entries, props, { sortBy: "Status" });
    expect(bySelectOrder.map((e) => e.id)).toEqual(["2", "4", "1", "3"]);
    const filtered = applyView(entries, props, { filters: [{ propertyId: "p-points", op: "gte", value: 5 }] });
    expect(filtered.map((e) => e.id)).toEqual(["2", "4"]);
    const titled = applyView(entries, props, { filters: [{ propertyId: "title", op: "contains", value: "ta" }] });
    expect(titled.map((e) => e.id)).toEqual(["2", "4"]);
    const checked = applyView(entries, props, { filters: [{ propertyId: "p-shipped", op: "checked" }] });
    expect(checked.map((e) => e.id)).toEqual(["1"]);
  });

  it("groups for board view", () => {
    const groups = groupEntries(entries, status);
    expect(groups.map((g) => [g.label, g.entries.length])).toEqual([
      ["No Status", 1],
      ["Todo", 1],
      ["Doing", 1],
      ["Done", 1]
    ]);
    expect(valueForGroup(status, "__none__")).toBeNull();
    expect(valueForGroup(shipped, "true")).toBe(true);
  });
});

describe("roles", () => {
  it("ranks roles", () => {
    expect(hasRole("admin", "editor")).toBe(true);
    expect(hasRole("viewer", "editor")).toBe(false);
    expect(hasRole(null, "viewer")).toBe(false);
  });
});
