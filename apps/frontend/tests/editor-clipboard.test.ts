import { describe, it, expect } from "bun:test";
import { blocksToClipboard, htmlToBlocks, textToBlocks } from "../src/lib/editor/clipboard";
import { createBlock } from "../src/lib/editor/schema";

describe("clipboard", () => {
  it("maps pasted HTML structure to blocks and inline marks", () => {
    const html = `
      <meta charset="utf-8"><h2>Plan</h2>
      <p>Ship <b>fast</b> and <em>safe</em>, see <a href="https://x.dev">docs</a>.</p>
      <ul><li>one</li><li><input type="checkbox" checked> done item</li></ul>
      <ol><li>first</li></ol>
      <blockquote>quoted</blockquote>
      <pre><code>const a = 1;
const b = 2;</code></pre>
      <hr>`;
    const blocks = htmlToBlocks(html);
    expect(blocks.map((b) => b.type)).toEqual(["heading", "paragraph", "bulleted_list", "todo", "numbered_list", "quote", "code", "divider"]);
    expect(blocks[0].props).toMatchObject({ text: "Plan", level: 2 });
    expect(blocks[1].props.text).toBe("Ship **fast** and _safe_, see [docs](https://x.dev).");
    expect(blocks[3].props).toMatchObject({ text: "done item", done: true });
    expect(blocks[6].props.text).toBe("const a = 1;\nconst b = 2;");
  });

  it("strips scripts, styles, attributes and unsafe links", () => {
    const blocks = htmlToBlocks(`<style>p{}</style><script>alert(1)</script><p onclick="x()">hi <a href="javascript:evil()">there</a> &amp; &lt;b&gt;</p>`);
    expect(blocks).toHaveLength(1);
    expect(blocks[0].props.text).toBe("hi there & <b>");
  });

  it("parses multi-line plain text via markdown shortcuts", () => {
    expect(textToBlocks("# T\n- a\n[x] b").map((b) => b.type)).toEqual(["heading", "bulleted_list", "todo"]);
  });

  it("produces plain text and HTML for copy", () => {
    const out = blocksToClipboard([createBlock("heading", { text: "Hi", level: 1 }), createBlock("todo", { text: "**x**", done: true })]);
    expect(out["text/plain"]).toBe("# Hi\n[x] **x**");
    expect(out["text/html"]).toBe('<h1>Hi</h1><ul><li><input type="checkbox" checked> <strong>x</strong></li></ul>');
    expect(htmlToBlocks(out["text/html"]).map((b) => b.type)).toEqual(["heading", "todo"]);
  });
});
