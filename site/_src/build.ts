/**
 * Static site generator for site/ — no dependencies, run with `bun site/_src/build.ts`.
 *
 *   site/_src/index.html        landing page body
 *   site/_src/docs/*.html       documentation bodies, each starting with a front-matter comment:
 *                               <!-- title: …; group: …; order: N; description: … -->
 *
 * Output: site/index.html, site/docs/<slug>.html and site/assets/search-index.js.
 * The generated files are plain HTML and work from any static host (or straight from disk).
 */
import { readdirSync, readFileSync, writeFileSync, mkdirSync } from "node:fs";
import { join, basename } from "node:path";

const src = import.meta.dir;
const site = join(src, "..");
const REPO = "https://github.com/berkormanli/leyra";

const GROUPS = ["Getting started", "Using Leyra", "Extending", "Reference"];

interface Doc {
  slug: string;
  title: string;
  group: string;
  order: number;
  description: string;
  body: string;
  headings: { id: string; text: string; level: number }[];
}

const slugify = (s: string) =>
  s
    .toLowerCase()
    .replace(/<[^>]+>/g, "")
    .replace(/&[a-z]+;/g, "")
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-|-$/g, "");

const stripTags = (s: string) =>
  s
    .replace(/<[^>]+>/g, " ")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&amp;/g, "&")
    .replace(/&quot;/g, '"')
    .replace(/&#39;/g, "'")
    .replace(/\s+/g, " ")
    .trim();

const parseFrontMatter = (raw: string) => {
  const m = raw.match(/^<!--([\s\S]*?)-->/);
  if (!m) throw new Error("missing front matter");
  const meta: Record<string, string> = {};
  for (const part of m[1].split(";")) {
    const idx = part.indexOf(":");
    if (idx > 0) meta[part.slice(0, idx).trim()] = part.slice(idx + 1).trim();
  }
  return { meta, body: raw.slice(m[0].length).trim() };
};

/** Adds ids to h2/h3 that lack one and collects them for the table of contents. */
const withHeadingIds = (body: string) => {
  const headings: Doc["headings"] = [];
  const seen = new Set<string>();
  const out = body.replace(/<h([23])((?:\s[^>]*)?)>([\s\S]*?)<\/h\1>/g, (_all, level: string, attrs: string, inner: string) => {
    const existing = attrs.match(/\sid="([^"]+)"/);
    let id = existing ? existing[1] : slugify(inner);
    while (!existing && seen.has(id)) id += "-2";
    seen.add(id);
    headings.push({ id, text: stripTags(inner), level: Number(level) });
    const a = existing ? attrs : `${attrs} id="${id}"`;
    return `<h${level}${a}>${inner}<a class="anchor" href="#${id}" aria-label="Link to this section">#</a></h${level}>`;
  });
  return { body: out, headings };
};

const docs: Doc[] = readdirSync(join(src, "docs"))
  .filter((f) => f.endsWith(".html"))
  .map((file) => {
    const { meta, body } = parseFrontMatter(readFileSync(join(src, "docs", file), "utf8"));
    const { body: withIds, headings } = withHeadingIds(body);
    return {
      slug: basename(file, ".html"),
      title: meta.title,
      group: meta.group,
      order: Number(meta.order ?? 99),
      description: meta.description ?? "",
      body: withIds,
      headings
    };
  })
  .sort((a, b) => GROUPS.indexOf(a.group) - GROUPS.indexOf(b.group) || a.order - b.order);

for (const d of docs) if (!GROUPS.includes(d.group)) throw new Error(`${d.slug}: unknown group "${d.group}"`);

const logo = `<svg class="logo-mark" viewBox="0 0 32 32" aria-hidden="true"><rect x="3" y="5" width="18" height="14" rx="3.5" class="lm-a"/><rect x="11" y="13" width="18" height="14" rx="3.5" class="lm-b"/><rect x="16.5" y="17" width="2" height="6" rx="1" class="lm-c"/></svg>`;

const themeScript = `<script>try{var t=localStorage.getItem("leyra-theme");if(t)document.documentElement.dataset.theme=t}catch(e){}</script>`;

const header = (root: string, active: "home" | "docs") => `
<a class="skip" href="#main">Skip to content</a>
<header class="topbar">
  <div class="topbar-inner">
    <a class="brand" href="${root}index.html" aria-label="Leyra home">${logo}<span>Leyra</span></a>
    <nav class="topnav" aria-label="Primary">
      ${
        active === "home"
          ? `<a href="#features">Features</a><a href="#sync">How sync works</a><a href="#self-host">Self-host</a>`
          : `<a href="${root}index.html">Overview</a>`
      }
      <a href="${root}docs/index.html"${active === "docs" ? ' aria-current="page"' : ""}>Docs</a>
      <a href="${REPO}">GitHub</a>
    </nav>
    <div class="topbar-tools">
      <button class="search-trigger" type="button" data-search-open aria-label="Search the docs">
        <svg viewBox="0 0 20 20" aria-hidden="true"><circle cx="8.5" cy="8.5" r="5.5"/><path d="m13 13 4 4"/></svg>
        <span class="search-trigger-label">Search docs</span><kbd data-mod-key>Ctrl K</kbd>
      </button>
      <button class="icon-btn" type="button" data-theme-toggle aria-label="Toggle dark mode">
        <svg class="i-sun" viewBox="0 0 20 20" aria-hidden="true"><circle cx="10" cy="10" r="3.5"/><path d="M10 2v2M10 16v2M2 10h2M16 10h2M4.3 4.3l1.4 1.4M14.3 14.3l1.4 1.4M4.3 15.7l1.4-1.4M14.3 5.7l1.4-1.4"/></svg>
        <svg class="i-moon" viewBox="0 0 20 20" aria-hidden="true"><path d="M16 12.5A6.5 6.5 0 0 1 7.5 4a6.5 6.5 0 1 0 8.5 8.5Z"/></svg>
      </button>
      ${active === "docs" ? `<button class="icon-btn nav-toggle" type="button" data-nav-toggle aria-label="Open docs navigation" aria-expanded="false"><svg viewBox="0 0 20 20" aria-hidden="true"><path d="M3 6h14M3 10h14M3 14h14"/></svg></button>` : ""}
    </div>
  </div>
</header>`;

const searchDialog = `
<dialog class="search-dialog" data-search-dialog aria-label="Search the docs">
  <form method="dialog" class="search-box" role="search">
    <svg viewBox="0 0 20 20" aria-hidden="true"><circle cx="8.5" cy="8.5" r="5.5"/><path d="m13 13 4 4"/></svg>
    <input type="search" placeholder="Search the docs" autocomplete="off" spellcheck="false" data-search-input aria-label="Search the docs" />
    <button class="search-close" value="close" aria-label="Close search">Esc</button>
  </form>
  <ul class="search-results" data-search-results role="listbox" aria-label="Results"></ul>
  <p class="search-empty" data-search-empty hidden>No matches. Try a property type, an endpoint or an env var.</p>
</dialog>`;

const footer = (root: string) => `
<footer class="footer">
  <div class="footer-inner">
    <div class="footer-brand">
      <a class="brand" href="${root}index.html">${logo}<span>Leyra</span></a>
      <p>Pages and databases for teams that host their own tools.</p>
    </div>
    <nav class="footer-cols" aria-label="Footer">
      <div><h2>Start</h2><a href="${root}docs/quick-start.html">Quick start</a><a href="${root}docs/deployment.html">Deploy with Docker</a><a href="${root}docs/configuration.html">Configuration</a></div>
      <div><h2>Build on it</h2><a href="${root}docs/api.html">REST API</a><a href="${root}docs/sync-protocol.html">Sync protocol</a><a href="${root}docs/plugins.html">Plugins</a></div>
      <div><h2>Project</h2><a href="${REPO}">Source on GitHub</a><a href="${REPO}/issues">Report an issue</a><a href="${root}docs/development.html">Contribute</a></div>
    </nav>
  </div>
</footer>`;

const shell = (opts: { title: string; description: string; root: string; bodyClass: string; content: string; active: "home" | "docs" }) => `<!doctype html>
<!-- Generated by site/_src/build.ts. Edit the files in site/_src and run \`bun site/_src/build.ts\`. -->
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<title>${opts.title}</title>
<meta name="description" content="${opts.description.replace(/"/g, "&quot;")}" />
<meta name="color-scheme" content="light dark" />
<link rel="icon" href="${opts.root}assets/favicon.svg" type="image/svg+xml" />
<link rel="preconnect" href="https://fonts.googleapis.com" />
<link rel="preconnect" href="https://fonts.gstatic.com" crossorigin />
<link rel="stylesheet" href="https://fonts.googleapis.com/css2?family=Schibsted+Grotesk:ital,wght@0,400..900;1,400..900&family=JetBrains+Mono:wght@400;600&display=swap" />
<link rel="stylesheet" href="${opts.root}assets/site.css" />
${themeScript}
</head>
<body class="${opts.bodyClass}" data-root="${opts.root}">
${header(opts.root, opts.active)}
${opts.content}
${footer(opts.root)}
${searchDialog}
<script src="${opts.root}assets/search-index.js" defer></script>
<script src="${opts.root}assets/site.js" defer></script>
</body>
</html>
`;

const sidebar = (current: string) =>
  GROUPS.map(
    (g) => `<div class="side-group"><h2>${g}</h2><ul>${docs
      .filter((d) => d.group === g)
      .map((d) => `<li><a href="${d.slug}.html"${d.slug === current ? ' aria-current="page"' : ""}>${d.title}</a></li>`)
      .join("")}</ul></div>`
  ).join("");

const toc = (d: Doc) => {
  const items = d.headings.filter((h) => h.level === 2);
  if (items.length < 2) return "";
  return `<nav class="toc" aria-label="On this page"><h2>On this page</h2><ul>${items
    .map((h) => `<li><a href="#${h.id}">${h.text}</a></li>`)
    .join("")}</ul></nav>`;
};

mkdirSync(join(site, "docs"), { recursive: true });
mkdirSync(join(site, "assets"), { recursive: true });

docs.forEach((d, i) => {
  const prev = docs[i - 1];
  const next = docs[i + 1];
  const pager = `<nav class="pager" aria-label="Previous and next page">${
    prev ? `<a class="pager-prev" href="${prev.slug}.html"><span>Previous</span>${prev.title}</a>` : "<span></span>"
  }${next ? `<a class="pager-next" href="${next.slug}.html"><span>Next</span>${next.title}</a>` : ""}</nav>`;
  const content = `
<div class="docs-layout">
  <aside class="sidebar" data-sidebar aria-label="Documentation">
    <nav>${sidebar(d.slug)}</nav>
  </aside>
  <main id="main" class="doc">
    <p class="doc-group">${d.group}</p>
    <h1>${d.title}</h1>
    ${d.description ? `<p class="doc-lede">${d.description}</p>` : ""}
    <div class="prose">
${d.body}
    </div>
    <p class="doc-edit"><a href="${REPO}/blob/main/site/_src/docs/${d.slug}.html">Edit this page on GitHub</a></p>
    ${pager}
  </main>
  ${toc(d)}
</div>`;
  writeFileSync(
    join(site, "docs", `${d.slug}.html`),
    shell({ title: `${d.title} – Leyra docs`, description: d.description || d.title, root: "../", bodyClass: "page-docs", content, active: "docs" })
  );
});

const landing = readFileSync(join(src, "index.html"), "utf8");
writeFileSync(
  join(site, "index.html"),
  shell({
    title: "Leyra – pages and databases that keep working offline",
    description:
      "Leyra is an open-source, self-hosted workspace for pages and databases. Edits sync in real time with Yjs and merge cleanly after time offline.",
    root: "",
    bodyClass: "page-home",
    content: landing,
    active: "home"
  })
);

// Search index: one entry per page and per section, embedded as a script so it also works from file://.
const entries: { t: string; s?: string; u: string; x: string; g: string }[] = [];
for (const d of docs) {
  entries.push({ t: d.title, u: `docs/${d.slug}.html`, x: stripTags(d.description), g: d.group });
  const parts = d.body.split(/(?=<h[23][\s>])/);
  for (const part of parts) {
    const h = part.match(/^<h[23][^>]*\sid="([^"]+)"[^>]*>([\s\S]*?)<a class="anchor"/);
    if (!h) continue;
    const text = stripTags(part.replace(/^<h[23][\s\S]*?<\/h[23]>/, "")).replace(/#\s*/g, "");
    entries.push({ t: d.title, s: stripTags(h[2]), u: `docs/${d.slug}.html#${h[1]}`, x: text.slice(0, 600), g: d.group });
  }
}
writeFileSync(join(site, "assets", "search-index.js"), `window.LEYRA_SEARCH=${JSON.stringify(entries)};\n`);

console.log(`site: built index.html, ${docs.length} docs pages, ${entries.length} search entries`);
