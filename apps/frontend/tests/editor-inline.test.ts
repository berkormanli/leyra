import { describe, it, expect } from "bun:test";
import { highlightInline, renderInline, stripInline } from "../src/lib/editor/inline";
import { detectShortcut } from "../src/lib/editor/parser";
import { filterCommands } from "../src/lib/editor/commands";
import { matchKey, shortcutLabel } from "../src/lib/editor/keymap";
import { listOrdinals } from "../src/lib/editor/model";
import { createBlock } from "../src/lib/editor/schema";

const textContent = (html: string) =>
  html
    .replace(/<br>$/, "")
    .replace(/<[^>]+>/g, "")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&#39;/g, "'")
    .replace(/&amp;/g, "&");

describe("inline rendering", () => {
  it("renders marks and escapes HTML", () => {
    expect(renderInline("**bold** and _it_ and `x<y` ~~no~~")).toBe("<strong>bold</strong> and <em>it</em> and <code>x&lt;y</code> <s>no</s>");
    expect(renderInline("<img src=x onerror=alert(1)>")).toBe("&lt;img src=x onerror=alert(1)&gt;");
    expect(renderInline("[a](javascript:alert(1))")).not.toContain("<a");
    expect(renderInline("[a](javascript:void)")).toBe("a");
    expect(renderInline("[docs](https://x.dev)")).toContain('href="https://x.dev"');
    expect(stripInline("**a** [b](https://c) `d`")).toBe("a b d");
  });

  it("highlights without changing the text content (caret offsets stay 1:1)", () => {
    for (const raw of ["plain", "**bold** _it_", "a `code` b", "[l](https://x.y) ~~s~~", "<script>&\"'", "snake_case_name", "trailing\n"]) {
      expect(textContent(highlightInline(raw))).toBe(raw);
    }
    expect(highlightInline("**b**")).toBe('<span class="mk">**</span><strong>b</strong><span class="mk">**</span>');
    expect(highlightInline("[x](javascript:1)")).not.toContain("href");
  });
});

describe("editor commands & shortcuts", () => {
  it("detects markdown shortcuts", () => {
    expect(detectShortcut("## Title")).toEqual({ type: "heading", props: { level: 2 }, text: "Title" });
    expect(detectShortcut("- item")?.type).toBe("bulleted_list");
    expect(detectShortcut("1. item")?.type).toBe("numbered_list");
    expect(detectShortcut("[] task")).toEqual({ type: "todo", props: { done: false }, text: "task" });
    expect(detectShortcut("[x] done")?.props).toEqual({ done: true });
    expect(detectShortcut("> quote")?.type).toBe("quote");
    expect(detectShortcut("```ts")).toEqual({ type: "code", props: { language: "ts" }, text: "" });
    expect(detectShortcut("---")?.type).toBe("divider");
    expect(detectShortcut("plain text")).toBeNull();
    expect(detectShortcut("#hashtag")).toBeNull();
  });

  it("filters slash commands by label and keyword", () => {
    expect(filterCommands("todo")[0].id).toBe("todo");
    expect(filterCommands("h2")[0].id).toBe("h2");
    expect(filterCommands("table").map((c) => c.id)).toContain("database_view");
    expect(filterCommands("zzz")).toEqual([]);
    expect(filterCommands("").length).toBeGreaterThan(10);
  });

  it("matches key bindings per platform", () => {
    const ev = { key: "b", metaKey: true, ctrlKey: false, shiftKey: false, altKey: false };
    expect(matchKey(ev, "Mod+b", true)).toBe(true);
    expect(matchKey(ev, "Mod+b", false)).toBe(false);
    expect(matchKey({ ...ev, key: "Z", shiftKey: true }, "Mod+Shift+z", true)).toBe(true);
    expect(matchKey({ ...ev, key: "z", shiftKey: true }, "Mod+z", true)).toBe(false);
    expect(shortcutLabel("Mod+Shift+z", true)).toBe("⌘⇧Z");
    expect(shortcutLabel("Mod+b", false)).toBe("Ctrl+B");
  });

  it("numbers consecutive list items", () => {
    const a = createBlock("numbered_list", { text: "a" });
    const b = createBlock("numbered_list", { text: "b" });
    const p = createBlock("paragraph", { text: "break" });
    const c = createBlock("numbered_list", { text: "c" });
    const ordinals = listOrdinals([a, b, p, c]);
    expect([ordinals.get(a.id), ordinals.get(b.id), ordinals.get(c.id)]).toEqual([1, 2, 1]);
  });
});
