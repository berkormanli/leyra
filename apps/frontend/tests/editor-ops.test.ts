import { describe, it, expect } from "bun:test";
import {
  changeBlockType,
  duplicateBlock,
  insertBlock,
  insertDivider,
  insertEmbed,
  insertLink,
  mergeWithPrevious,
  moveBlock,
  moveBlockTo,
  removeBlock,
  splitBlock,
  toggleMark,
  toggleTodo,
  updateBlockProps
} from "../src/lib/editor/ops";
import { createBlock, defaultBlock } from "../src/lib/editor/schema";

const para = (text: string, id: string = crypto.randomUUID()) => ({ ...createBlock("paragraph", { text }), id });

describe("editor ops", () => {
  it("inserts after a block, removes and updates props", () => {
    const a = para("a", "a");
    const b = para("b", "b");
    const inserted = insertBlock([a, b], para("x", "x"), "a");
    expect(inserted.map((x) => x.id)).toEqual(["a", "x", "b"]);
    expect(insertBlock([a], para("y", "y"), null).map((x) => x.id)).toEqual(["y", "a"]);
    expect(removeBlock(inserted, "x").map((x) => x.id)).toEqual(["a", "b"]);
    expect(updateBlockProps([a], "a", { text: "Hello" })[0].props.text).toBe("Hello");
  });

  it("inserts divider/embed and toggles todos", () => {
    const withDivider = insertDivider([]);
    expect(withDivider[0].type).toBe("divider");
    expect(insertEmbed(withDivider, "https://example.com")[1].props.url).toBe("https://example.com");
    const todo = createBlock("todo", { text: "Task", done: false });
    expect(toggleTodo([todo], todo.id)[0].props.done).toBe(true);
  });

  it("duplicates with a new id and moves blocks", () => {
    const block = defaultBlock();
    const dup = duplicateBlock([block], block.id);
    expect(dup).toHaveLength(2);
    expect(dup[1].id).not.toBe(block.id);
    const a = para("a", "a");
    const b = para("b", "b");
    const c = para("c", "c");
    expect(moveBlock([a, b], "a", "down").map((x) => x.id)).toEqual(["b", "a"]);
    expect(moveBlock([a, b], "a", "up").map((x) => x.id)).toEqual(["a", "b"]);
    expect(moveBlockTo([a, b, c], 0, 2).map((x) => x.id)).toEqual(["b", "c", "a"]);
  });

  it("splits text blocks and continues lists", () => {
    const p = para("hello world", "p");
    const { blocks, caret } = splitBlock([p], "p", 5);
    expect(blocks.map((b) => b.props.text)).toEqual(["hello", " world"]);
    expect(caret).toEqual({ blockId: blocks[1].id, offset: 0 });

    const item = { ...createBlock("bulleted_list", { text: "one" }), id: "li" };
    const split = splitBlock([item], "li", 3);
    expect(split.blocks[1].type).toBe("bulleted_list");

    const heading = { ...createBlock("heading", { text: "Title", level: 1 }), id: "h" };
    expect(splitBlock([heading], "h", 5).blocks[1].type).toBe("paragraph");

    const emptyTodo = { ...createBlock("todo", { text: "" }), id: "t" };
    const exited = splitBlock([emptyTodo], "t", 0);
    expect(exited.blocks).toHaveLength(1);
    expect(exited.blocks[0].type).toBe("paragraph");
  });

  it("merges with the previous block", () => {
    const a = para("foo", "a");
    const b = para("bar", "b");
    const merged = mergeWithPrevious([a, b], "b");
    expect(merged.blocks.map((x) => x.props.text)).toEqual(["foobar"]);
    expect(merged.caret).toEqual({ blockId: "a", offset: 3 });
    const divider = { ...createBlock("divider"), id: "d" };
    const overDivider = mergeWithPrevious([divider, b], "b");
    expect(overDivider.blocks.map((x) => x.id)).toEqual(["b"]);
    expect(mergeWithPrevious([a], "a").caret).toBeNull();
  });

  it("changes type keeping text", () => {
    const p = para("Some text", "p");
    const h = changeBlockType([p], "p", "heading");
    expect(h[0]).toMatchObject({ type: "heading", props: { text: "Some text", level: 1 } });
    expect(changeBlockType(h, "p", "divider")[0].props).toEqual({});
  });

  it("toggles marks and links", () => {
    expect(toggleMark("make it bold", 8, 12, "bold")).toEqual({ text: "make it **bold**", start: 10, end: 14 });
    expect(toggleMark("make it **bold**", 10, 14, "bold")).toEqual({ text: "make it bold", start: 8, end: 12 });
    expect(toggleMark("make it **bold**", 8, 16, "bold")).toEqual({ text: "make it bold", start: 8, end: 12 });
    expect(toggleMark("x", 0, 1, "code").text).toBe("`x`");
    expect(insertLink("see docs", 4, 8, "https://x.dev").text).toBe("see [docs](https://x.dev)");
  });
});
