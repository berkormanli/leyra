/**
 * Renders the markdown-ish inline marks stored in block text (**bold**, _italic_, `code`, ~~strike~~,
 * [label](url)) to HTML. Input is escaped first; only http(s)/mailto links are emitted.
 */
const escapeHtml = (value: string) =>
  value.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;").replace(/'/g, "&#39;");

const SAFE_URL = /^(https?:\/\/|mailto:)/i;

export const renderInline = (text: string): string => {
  const codeSpans: string[] = [];
  // Protect code spans from further formatting.
  let html = escapeHtml(text).replace(/`([^`\n]+)`/g, (_m, code: string) => {
    codeSpans.push(`<code>${code}</code>`);
    return `\u0000${codeSpans.length - 1}\u0000`;
  });
  html = html
    .replace(/\[([^\]\n]+)\]\(([^)\s]+)\)/g, (_m, label: string, href: string) => {
      const decoded = href.replace(/&amp;/g, "&");
      if (!SAFE_URL.test(decoded)) return label;
      return `<a href="${href}" target="_blank" rel="noopener noreferrer">${label}</a>`;
    })
    .replace(/\*\*([^*\n]+)\*\*/g, "<strong>$1</strong>")
    .replace(/~~([^~\n]+)~~/g, "<s>$1</s>")
    .replace(/(^|[^\w])_([^_\n]+)_(?=[^\w]|$)/g, "$1<em>$2</em>")
    .replace(/(^|[^*])\*([^*\n]+)\*(?=[^*]|$)/g, "$1<em>$2</em>");
  // eslint-disable-next-line no-control-regex
  return html.replace(/\u0000(\d+)\u0000/g, (_m, i: string) => codeSpans[Number(i)]).replace(/\n/g, "<br>");
};

/** Plain text without mark syntax (used for previews/titles). */
export const stripInline = (text: string): string =>
  text
    .replace(/`([^`]+)`/g, "$1")
    .replace(/\[([^\]]+)\]\([^)]+\)/g, "$1")
    .replace(/\*\*([^*]+)\*\*/g, "$1")
    .replace(/~~([^~]+)~~/g, "$1")
    .replace(/(^|[^\w])_([^_]+)_(?=[^\w]|$)/g, "$1$2");

const MARK_RE = /(`)([^`\n]+)(`)|(\[)([^\]\n]+)(\]\(([^)\s]+)\))|(\*\*)([^*\n]+)(\*\*)|(~~)([^~\n]+)(~~)|(?<=^|[^\w])(_)([^_\n]+)(_)(?=[^\w]|$)/g;

const mk = (s: string) => `<span class="mk">${escapeHtml(s)}</span>`;

/**
 * Syntax-highlights raw block text for the contenteditable surface. The produced DOM's textContent is
 * exactly `raw` (markers are wrapped in `.mk` spans and hidden via CSS when the block isn't focused),
 * so caret offsets in the DOM equal offsets in the Y.Text.
 */
export const highlightInline = (raw: string): string => {
  let out = "";
  let last = 0;
  for (const m of raw.matchAll(MARK_RE)) {
    const index = m.index ?? 0;
    out += escapeHtml(raw.slice(last, index));
    if (m[1]) out += `${mk("`")}<code>${escapeHtml(m[2])}</code>${mk("`")}`;
    else if (m[4]) {
      const href = m[7];
      const safe = SAFE_URL.test(href);
      out += `${mk("[")}<a${safe ? ` href="${escapeHtml(href)}" target="_blank" rel="noopener noreferrer"` : ""}>${escapeHtml(m[5])}</a>${mk(m[6])}`;
    } else if (m[8]) out += `${mk("**")}<strong>${escapeHtml(m[9])}</strong>${mk("**")}`;
    else if (m[11]) out += `${mk("~~")}<s>${escapeHtml(m[12])}</s>${mk("~~")}`;
    else if (m[14]) out += `${mk("_")}<em>${escapeHtml(m[15])}</em>${mk("_")}`;
    last = index + m[0].length;
  }
  out += escapeHtml(raw.slice(last));
  // A trailing newline needs a <br> to render an empty last line; <br> adds nothing to textContent.
  if (raw.endsWith("\n")) out += "<br>";
  return out;
};
