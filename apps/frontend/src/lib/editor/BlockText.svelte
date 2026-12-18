<script lang="ts">
  import { onMount } from "svelte";
  import { highlightInline } from "./inline";
  import { getCaretOffset, setCaretOffset } from "./model";

  export let text = "";
  export let placeholder = "";
  export let readOnly = false;
  export let multiline = false;
  /** Code blocks skip inline mark highlighting. */
  export let plain = false;
  export let className = "";
  export let onChange: (raw: string) => void = () => {};
  export let onKey: (event: KeyboardEvent, sel: { start: number; end: number }) => boolean = () => false;
  export let onPaste: (data: DataTransfer, sel: { start: number; end: number }) => boolean = () => false;
  export let onFocus: () => void = () => {};
  export let onBlur: () => void = () => {};
  export let onSelect: (sel: { start: number; end: number }) => void = () => {};

  let el: HTMLDivElement;
  let composing = false;
  let mode: "plaintext-only" | "true" = "plaintext-only";

  const render = (raw: string) => (plain ? escape(raw) + (raw.endsWith("\n") ? "<br>" : "") : highlightInline(raw));
  const escape = (s: string) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");

  /** Reads the raw text; `textContent` excludes the trailing <br> helper. */
  const readRaw = () => (el.textContent ?? "").replace(/\u00a0/g, " ");

  const paint = (raw: string, keepCaret: boolean) => {
    const html = render(raw);
    if (el.innerHTML === html) return;
    const caret = keepCaret && document.activeElement === el ? getCaretOffset(el) : null;
    el.innerHTML = html;
    if (caret) setCaretOffset(el, Math.min(caret.start, raw.length), Math.min(caret.end, raw.length));
  };

  // External updates (remote edits, undo) repaint while keeping the caret.
  $: if (el && !composing && text !== readRaw()) paint(text, true);

  onMount(() => {
    try {
      el.contentEditable = "plaintext-only";
      if (el.contentEditable !== "plaintext-only") mode = "true";
    } catch {
      mode = "true";
    }
    if (readOnly) el.contentEditable = "false";
    else el.contentEditable = mode;
    paint(text, false);
  });

  $: if (el) el.contentEditable = readOnly ? "false" : mode;

  const selection = () => getCaretOffset(el) ?? { start: 0, end: 0 };

  export const focusAt = (start: number, end = start) => {
    if (!el) return;
    el.focus({ preventScroll: false });
    setCaretOffset(el, Math.max(0, Math.min(start, readRaw().length)), Math.max(0, Math.min(end, readRaw().length)));
  };
  export const focusEnd = () => focusAt(readRaw().length);
  export const getSelection = selection;
  export const element = () => el;

  /** Replaces [start, end) with `insert` and moves the caret after it. */
  export const replaceRange = (start: number, end: number, insert: string) => {
    const raw = readRaw();
    const next = raw.slice(0, start) + insert + raw.slice(end);
    el.innerHTML = render(next);
    setCaretOffset(el, start + insert.length);
    onChange(next);
  };

  const handleInput = () => {
    if (composing) return;
    const raw = readRaw();
    paint(raw, true);
    onChange(raw);
  };

  const handleKeydown = (event: KeyboardEvent) => {
    if (composing || event.isComposing) return;
    const sel = selection();
    if (onKey(event, sel)) {
      event.preventDefault();
      return;
    }
    if (event.key === "Enter" && (multiline || event.shiftKey)) {
      event.preventDefault();
      replaceRange(sel.start, sel.end, "\n");
    } else if (event.key === "Tab" && multiline) {
      event.preventDefault();
      replaceRange(sel.start, sel.end, "  ");
    }
  };

  const handlePaste = (event: ClipboardEvent) => {
    if (readOnly || !event.clipboardData) return;
    event.preventDefault();
    const sel = selection();
    if (onPaste(event.clipboardData, sel)) return;
    const value = event.clipboardData.getData("text/plain");
    replaceRange(sel.start, sel.end, multiline ? value : value.replace(/\r?\n/g, " "));
  };

  const handleClick = (event: MouseEvent) => {
    const link = (event.target as HTMLElement).closest("a");
    // Links open on Cmd/Ctrl+click while editing (plain click positions the caret).
    if (link && (event.metaKey || event.ctrlKey || readOnly)) {
      event.preventDefault();
      window.open(link.href, "_blank", "noopener");
    }
  };
</script>

<div
  bind:this={el}
  class="block-text {className}"
  class:readonly={readOnly}
  class:multiline
  role="textbox"
  tabindex="0"
  aria-multiline={multiline}
  aria-label={placeholder || "Block"}
  data-placeholder={placeholder}
  spellcheck={!plain}
  on:input={handleInput}
  on:keydown={handleKeydown}
  on:paste={handlePaste}
  on:click={handleClick}
  on:focus={onFocus}
  on:blur={onBlur}
  on:keyup={() => onSelect(selection())}
  on:mouseup={() => onSelect(selection())}
  on:compositionstart={() => (composing = true)}
  on:compositionend={() => {
    composing = false;
    handleInput();
  }}
/>

<style>
  .block-text {
    outline: none;
    white-space: pre-wrap;
    word-break: break-word;
    min-height: 1.5em;
    caret-color: var(--text);
    flex: 1;
    min-width: 0;
  }
  .block-text:empty::before {
    content: attr(data-placeholder);
    color: var(--text-faint);
    pointer-events: none;
  }
  .block-text:not(:focus):empty::before {
    content: "";
  }
  .block-text :global(.mk) {
    color: var(--text-faint);
  }
  .block-text:not(:focus) :global(.mk) {
    display: none;
  }
  .block-text :global(a) {
    color: var(--text);
    text-decoration: underline;
    text-decoration-color: var(--text-faint);
    text-underline-offset: 2px;
  }
  .block-text :global(a[href]) {
    cursor: pointer;
  }
</style>
