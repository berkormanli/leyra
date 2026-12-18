<script lang="ts">
  import { goto } from "$app/navigation";
  import { onMount, tick } from "svelte";
  import { searchApi, type SearchHit, type PageSummary } from "$lib/api";

  export let workspaceId: string;
  export let pages: PageSummary[] = [];
  export let onClose: () => void;

  let query = "";
  let hits: SearchHit[] = [];
  let active = 0;
  let input: HTMLInputElement;
  let loading = false;
  let error = "";
  let timer: ReturnType<typeof setTimeout> | null = null;
  let requestId = 0;

  const toHit = (p: PageSummary): SearchHit => ({ id: p.id, kind: "page", title: p.title, workspaceId, icon: p.icon });

  /** Local title matches give instant results (and work offline); server results add full-text hits. */
  $: localHits = query.trim()
    ? pages
        .filter((p) => p.title.toLowerCase().includes(query.trim().toLowerCase()))
        .slice(0, 5)
        .map(toHit)
    : pages.slice(0, 6).map(toHit);
  $: merged = [...localHits, ...hits.filter((h) => !localHits.some((l) => l.id === h.id))];
  $: if (active >= merged.length) active = 0;

  const run = (value: string) => {
    if (timer) clearTimeout(timer);
    if (!value.trim()) {
      hits = [];
      return;
    }
    timer = setTimeout(async () => {
      const id = ++requestId;
      loading = true;
      try {
        const res = await searchApi.search(value, workspaceId);
        if (id !== requestId) return;
        hits = res.hits;
        error = res.error ? "Full-text search is unavailable right now; showing title matches." : "";
      } catch {
        if (id === requestId) error = "Search is unavailable offline; showing title matches.";
      } finally {
        if (id === requestId) loading = false;
      }
    }, 180);
  };

  $: run(query);

  const open = (hit: SearchHit) => {
    onClose();
    void goto(hit.kind === "page" ? `/w/${hit.workspaceId}/p/${hit.id}` : `/w/${hit.workspaceId}/db/${hit.dbId}?entry=${hit.id}`);
  };

  const onKey = (e: KeyboardEvent) => {
    if (e.key === "Escape") onClose();
    else if (e.key === "ArrowDown") {
      e.preventDefault();
      active = (active + 1) % Math.max(1, merged.length);
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      active = (active - 1 + merged.length) % Math.max(1, merged.length);
    } else if (e.key === "Enter" && merged[active]) open(merged[active]);
  };

  onMount(async () => {
    await tick();
    input.focus();
  });

  /** Search snippets come from Meilisearch with <mark> highlights; everything else is escaped. */
  const safeSnippet = (s: string) =>
    s
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/&lt;mark&gt;/g, "<mark>")
      .replace(/&lt;\/mark&gt;/g, "</mark>");
</script>

<!-- svelte-ignore a11y-click-events-have-key-events a11y-no-static-element-interactions -->
<div class="backdrop" on:click|self={onClose}>
  <div class="modal" role="dialog" aria-modal="true" aria-label="Search">
    <input class="search" bind:this={input} bind:value={query} placeholder="Search pages and databases…" on:keydown={onKey} aria-label="Search" />
    <div class="results" role="listbox">
      {#if !query.trim()}<div class="menu-label">Recent pages</div>{/if}
      {#each merged as hit, i (hit.kind + hit.id)}
        <button class="menu-item result" class:active={i === active} role="option" aria-selected={i === active} on:mouseenter={() => (active = i)} on:click={() => open(hit)}>
          <span class="icon">{hit.kind === "page" ? hit.icon ?? "📄" : "▦"}</span>
          <span class="text">
            <span class="title">{hit.title || "Untitled"}</span>
            {#if hit.snippet}<span class="snippet">
              <!-- eslint-disable-next-line svelte/no-at-html-tags -- escaped by safeSnippet; only <mark> survives -->
              {@html safeSnippet(hit.snippet)}</span
            >{/if}
          </span>
          {#if hit.kind === "entry"}<span class="tag">{hit.dbName ?? "Database"}</span>{/if}
        </button>
      {:else}
        {#if query.trim() && !loading}<p class="faint none">No results for “{query}”.</p>{/if}
      {/each}
      {#if loading}<p class="faint none">Searching…</p>{/if}
      {#if error}<p class="faint none">{error}</p>{/if}
    </div>
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    background: rgba(15, 15, 15, 0.45);
    z-index: 80;
    display: flex;
    justify-content: center;
    align-items: flex-start;
    padding-top: 12vh;
  }
  .modal {
    width: min(620px, calc(100vw - 32px));
    background: var(--bg);
    border-radius: 10px;
    box-shadow: var(--shadow);
    overflow: hidden;
  }
  .search {
    width: 100%;
    border: none;
    border-bottom: 1px solid var(--border);
    padding: 14px 16px;
    font-size: 17px;
    outline: none;
    background: transparent;
  }
  .results {
    max-height: 420px;
    overflow-y: auto;
    padding: 6px;
  }
  .result {
    align-items: flex-start;
  }
  .icon {
    width: 20px;
    flex-shrink: 0;
  }
  .text {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
  .title {
    font-weight: 500;
  }
  .snippet {
    font-size: 12px;
    color: var(--text-soft);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .none {
    padding: 8px;
    margin: 0;
    font-size: 14px;
  }
</style>
