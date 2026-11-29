import { blocksToMarkdown, createBlock, markdownToBlocks, MAX_HEADING_LEVEL, type BlockNode } from "@leyra/shared";
import { renderInline } from "./inline";

/**
 * Clipboard model (§6): pasted HTML is normalised to blocks — supported structure (headings, lists,
 * todos, quotes, code, hr, links, bold/italic/code/strike) is kept as block types and inline marks,
 * everything else (scripts, styles, attributes, unknown tags) is stripped.
 */

const ENTITIES: Record<string, string> = { amp: "&", lt: "<", gt: ">", quot: '"', apos: "'", nbsp: " " };
const decodeEntities = (s: string) =>
  s.replace(/&(#x[0-9a-f]+|#\d+|[a-z]+);/gi, (m, e: string) => {
    if (e[0] === "#") {
      const code = e[1].toLowerCase() === "x" ? parseInt(e.slice(2), 16) : parseInt(e.slice(1), 10);
      return Number.isFinite(code) ? String.fromCodePoint(code) : m;
    }
    return ENTITIES[e.toLowerCase()] ?? m;
  });

type Token = { kind: "open" | "close" | "self"; tag: string; attrs: string } | { kind: "text"; text: string };

const tokenize = (html: string): Token[] => {
  const cleaned = html
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/<(script|style|head|title|noscript|template)[\s\S]*?<\/\1>/gi, "")
    .replace(/<\/?(html|body|meta|link)[^>]*>/gi, "");
  const tokens: Token[] = [];
  const re = /<\/?([a-zA-Z][a-zA-Z0-9]*)([^>]*)>|([^<]+)/g;
  let m: RegExpExecArray | null;
  while ((m = re.exec(cleaned))) {
    if (m[3] !== undefined) tokens.push({ kind: "text", text: m[3] });
    else {
      const tag = m[1].toLowerCase();
      const isClose = m[0].startsWith("</");
      const isSelf = /\/\s*>$/.test(m[0]) || ["br", "hr", "img", "input"].includes(tag);
      tokens.push({ kind: isClose ? "close" : isSelf ? "self" : "open", tag, attrs: m[2] ?? "" });
    }
  }
  return tokens;
};

const attr = (attrs: string, name: string) => attrs.match(new RegExp(`${name}\\s*=\\s*("([^"]*)"|'([^']*)'|([^\\s>]+))`, "i"))?.slice(2).find((v) => v !== undefined);

const BLOCK_TAGS = new Set(["p", "div", "h1", "h2", "h3", "h4", "h5", "h6", "li", "blockquote", "pre", "tr", "section", "article", "header", "footer"]);

export const htmlToBlocks = (html: string): BlockNode[] => {
  const tokens = tokenize(html);
  const blocks: BlockNode[] = [];
  const listStack: Array<"ul" | "ol"> = [];
  let current: { type: BlockNode["type"]; level?: number; done?: boolean; text: string } | null = null;
  let inPre = 0;
  let inQuote = 0;
  let linkHref: string | null = null;

  const flush = () => {
    if (!current) return;
    const text = current.type === "code" ? current.text.replace(/\n$/, "") : current.text.replace(/[ \t]+/g, " ").replace(/ *\n */g, "\n").trim();
    if (text || current.type === "todo") {
      const props: Record<string, unknown> = { text };
      if (current.type === "heading") props.level = current.level ?? 1;
      if (current.type === "todo") props.done = Boolean(current.done);
      blocks.push(createBlock(current.type, props));
    }
    current = null;
  };
  const ensure = () => {
    current ??= { type: inQuote ? "quote" : "paragraph", text: "" };
    return current;
  };

  for (const token of tokens) {
    if (token.kind === "text") {
      const text = decodeEntities(token.text);
      if (!inPre && !current && !text.trim()) continue;
      ensure().text += inPre ? text : text.replace(/\s+/g, " ");
      continue;
    }
    const { tag } = token;
    if (token.kind === "self") {
      if (tag === "br") ensure().text += "\n";
      if (tag === "hr") {
        flush();
        blocks.push(createBlock("divider"));
      }
      if (tag === "input" && /type\s*=\s*["']?checkbox/i.test(token.attrs) && current) {
        current.type = "todo";
        current.done = /\bchecked\b/i.test(token.attrs);
      }
      if (tag === "img") {
        const src = attr(token.attrs, "src");
        if (src && /^https?:/i.test(src)) {
          flush();
          blocks.push(createBlock("embed", { url: src }));
        }
      }
      continue;
    }
    if (token.kind === "open") {
      if (tag === "ul" || tag === "ol") {
        flush();
        listStack.push(tag);
      } else if (tag === "pre") {
        flush();
        inPre += 1;
        current = { type: "code", text: "" };
      } else if (tag === "blockquote") {
        flush();
        inQuote += 1;
      } else if (/^h[1-6]$/.test(tag)) {
        flush();
        current = { type: "heading", level: Math.min(MAX_HEADING_LEVEL, Number(tag[1])), text: "" };
      } else if (tag === "li") {
        flush();
        current = { type: listStack[listStack.length - 1] === "ol" ? "numbered_list" : "bulleted_list", text: "" };
      } else if (BLOCK_TAGS.has(tag)) {
        if (!inPre) flush();
      } else if (!inPre) {
        const c = ensure();
        if (tag === "strong" || tag === "b") c.text += "**";
        else if (tag === "em" || tag === "i") c.text += "_";
        else if (tag === "code") c.text += "`";
        else if (tag === "s" || tag === "del" || tag === "strike") c.text += "~~";
        else if (tag === "a") {
          const href = attr(token.attrs, "href");
          linkHref = href && /^(https?:|mailto:)/i.test(href) ? href : null;
          if (linkHref) c.text += "[";
        }
      }
      continue;
    }
    // close
    if (tag === "ul" || tag === "ol") {
      flush();
      listStack.pop();
    } else if (tag === "pre") {
      flush();
      inPre = Math.max(0, inPre - 1);
    } else if (tag === "blockquote") {
      flush();
      inQuote = Math.max(0, inQuote - 1);
    } else if (BLOCK_TAGS.has(tag) || /^h[1-6]$/.test(tag)) {
      if (!inPre) flush();
    } else if (!inPre && current) {
      if (tag === "strong" || tag === "b") current.text += "**";
      else if (tag === "em" || tag === "i") current.text += "_";
      else if (tag === "code") current.text += "`";
      else if (tag === "s" || tag === "del" || tag === "strike") current.text += "~~";
      else if (tag === "a" && linkHref) {
        current.text += `](${linkHref})`;
        linkHref = null;
      }
    }
  }
  flush();
  // Clean up empty mark pairs produced by whitespace-only formatting.
  return blocks.map((b) => (typeof b.props.text === "string" ? { ...b, props: { ...b.props, text: b.props.text.replace(/\*\*\*\*|__|``|~~~~/g, "") } } : b));
};

/** Plain-text paste: one line stays inline, multiple lines become blocks via markdown shortcuts. */
export const textToBlocks = (text: string): BlockNode[] => markdownToBlocks(text);

export interface ClipboardPayload {
  "text/plain": string;
  "text/html": string;
}

export const blocksToClipboard = (blocks: BlockNode[]): ClipboardPayload => {
  const html = blocks
    .map((b) => {
      const text = renderInline(typeof b.props.text === "string" ? b.props.text : "");
      switch (b.type) {
        case "heading":
          return `<h${b.props.level ?? 1}>${text}</h${b.props.level ?? 1}>`;
        case "bulleted_list":
          return `<ul><li>${text}</li></ul>`;
        case "numbered_list":
          return `<ol><li>${text}</li></ol>`;
        case "todo":
          return `<ul><li><input type="checkbox"${b.props.done ? " checked" : ""}> ${text}</li></ul>`;
        case "quote":
          return `<blockquote>${text}</blockquote>`;
        case "code":
          return `<pre><code>${text.replace(/<br>/g, "\n")}</code></pre>`;
        case "divider":
          return "<hr>";
        case "embed":
          return b.props.url ? `<p><a href="${String(b.props.url).replace(/"/g, "&quot;")}">${String(b.props.url)}</a></p>` : "";
        default:
          return `<p>${text}</p>`;
      }
    })
    .join("");
  return { "text/plain": blocksToMarkdown(blocks), "text/html": html };
};
