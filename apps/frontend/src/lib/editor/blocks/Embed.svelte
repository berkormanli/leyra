<script lang="ts">
  import { filesApi } from "$lib/api";
  import type { BlockProps } from "../schema";

  export let props: BlockProps = {};
  export let workspaceId = "";
  export let readOnly = false;
  export let onUpdate: (props: BlockProps) => void = () => {};

  let draft = "";
  let uploading = false;
  let progress = 0;
  let error = "";
  let fileInput: HTMLInputElement;

  const IMAGE_RE = /\.(png|jpe?g|gif|webp|avif)(\?.*)?$/i;

  /** Converts watch/share URLs into embeddable player URLs; anything else renders as a link card. */
  export const toEmbedUrl = (url: string): string | null => {
    try {
      const u = new URL(url);
      if (u.hostname.endsWith("youtube.com") && u.searchParams.get("v")) return `https://www.youtube-nocookie.com/embed/${u.searchParams.get("v")}`;
      if (u.hostname === "youtu.be" && u.pathname.length > 1) return `https://www.youtube-nocookie.com/embed${u.pathname}`;
      if (u.hostname.endsWith("vimeo.com") && /^\/\d+/.test(u.pathname)) return `https://player.vimeo.com/video${u.pathname}`;
      if (u.hostname.endsWith("loom.com") && u.pathname.startsWith("/share/")) return `https://www.loom.com/embed/${u.pathname.slice(7)}`;
    } catch {
      return null;
    }
    return null;
  };

  $: url = typeof props.url === "string" ? props.url : "";
  $: fileId = typeof props.fileId === "string" ? props.fileId : "";
  $: mime = typeof props.mime === "string" ? props.mime : "";
  $: player = url ? toEmbedUrl(url) : null;
  $: isImage = (fileId && mime.startsWith("image/")) || (url && IMAGE_RE.test(url));
  $: host = (() => {
    try {
      return new URL(url).hostname;
    } catch {
      return url;
    }
  })();

  const submit = () => {
    const value = draft.trim();
    if (!value) return;
    try {
      const parsed = new URL(value.startsWith("http") ? value : `https://${value}`);
      if (parsed.protocol !== "http:" && parsed.protocol !== "https:") throw new Error();
      onUpdate({ url: parsed.toString() });
      error = "";
    } catch {
      error = "Enter a valid http(s) link";
    }
  };

  const upload = async (event: Event) => {
    const file = (event.target as HTMLInputElement).files?.[0];
    if (!file || !workspaceId) return;
    uploading = true;
    error = "";
    try {
      const record = await filesApi.upload(workspaceId, file, (p) => (progress = p));
      onUpdate({ fileId: record.id, name: record.name, mime: record.mime });
    } catch (err) {
      error = (err as Error).message;
    } finally {
      uploading = false;
      progress = 0;
    }
  };

  const openFile = async () => {
    const signed = await filesApi.download(fileId);
    window.open(signed.url, "_blank", "noopener");
  };
</script>

<div class="embed" contenteditable="false">
  {#if fileId}
    {#if isImage}
      <img src={filesApi.contentUrl(fileId)} alt={String(props.name ?? "")} loading="lazy" />
    {:else}
      <button class="file-card" on:click={openFile}>
        <span class="file-icon">📎</span>
        <span>{props.name ?? "File"}</span>
        <span class="faint">{mime}</span>
      </button>
    {/if}
  {:else if url}
    {#if player}
      <iframe title="Embedded media" src={player} allow="encrypted-media; picture-in-picture; fullscreen" allowfullscreen loading="lazy" />
    {:else if isImage}
      <img src={url} alt="" loading="lazy" referrerpolicy="no-referrer" />
    {:else}
      <a class="link-card" href={url} target="_blank" rel="noopener noreferrer">
        <span class="file-icon">🔗</span>
        <span class="link-text">
          <span>{host}</span>
          <span class="faint url">{url}</span>
        </span>
      </a>
    {/if}
  {:else if !readOnly}
    <form class="empty" on:submit|preventDefault={submit}>
      <input class="input" placeholder="Paste a link (YouTube, image, website)…" bind:value={draft} aria-label="Embed URL" />
      <button class="btn" type="submit">Embed</button>
      <span class="faint">or</span>
      <button class="btn" type="button" disabled={uploading || !workspaceId} on:click={() => fileInput.click()}>
        {uploading ? `Uploading ${Math.round(progress * 100)}%` : "Upload file"}
      </button>
      <input class="sr-only" type="file" bind:this={fileInput} on:change={upload} aria-label="Upload file" />
    </form>
  {:else}
    <div class="faint">Empty embed</div>
  {/if}
  {#if error}<p class="error-text">{error}</p>{/if}
</div>

<style>
  .embed {
    width: 100%;
    padding: 4px 0;
  }
  img {
    max-width: 100%;
    border-radius: 4px;
    display: block;
  }
  iframe {
    width: 100%;
    aspect-ratio: 16 / 9;
    border: none;
    border-radius: 4px;
  }
  .empty {
    display: flex;
    gap: 8px;
    align-items: center;
    background: var(--bg-soft);
    border-radius: var(--radius);
    padding: 10px;
  }
  .link-card,
  .file-card {
    display: flex;
    align-items: center;
    gap: 10px;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    padding: 10px 12px;
    text-decoration: none;
    background: var(--bg);
    width: 100%;
    text-align: left;
  }
  .link-card:hover,
  .file-card:hover {
    background: var(--bg-hover);
  }
  .link-text {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }
  .url {
    font-size: 12px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .file-icon {
    font-size: 18px;
  }
</style>
