<script lang="ts">
  import { onMount } from "svelte";
  import { formatValue, type DbProperty, type SelectOption } from "@leyra/shared";
  import { OPTION_COLORS, tagStyle } from "../views/table";

  export let property: DbProperty;
  export let value: unknown;
  export let readOnly = false;
  /** Called with the new value; select editors may also extend the property's options. */
  export let onCommit: (value: unknown) => void;
  export let onAddOption: (name: string) => Promise<SelectOption | null> = async () => null;
  export let relationOptions: Array<{ id: string; title: string }> = [];
  export let members: Array<{ userId: string; name: string | null; email: string }> = [];
  export let compact = false;

  let editing = false;
  let draft = "";
  let input: HTMLInputElement | undefined;
  let root: HTMLDivElement;
  let optionQuery = "";

  $: options = property.config?.options ?? [];
  $: display = formatValue(property, value);
  $: selected = Array.isArray(value) ? (value as string[]) : value ? [String(value)] : [];

  const start = () => {
    if (readOnly || property.type === "checkbox") return;
    draft = value === null || value === undefined ? "" : property.type === "date" ? String(value).slice(0, 10) : String(value);
    optionQuery = "";
    editing = true;
    setTimeout(() => input?.focus(), 0);
  };

  const commit = () => {
    if (!editing) return;
    editing = false;
    if (property.type === "number") onCommit(draft === "" ? null : Number(draft));
    else if (["text", "url", "date"].includes(property.type)) {
      if (draft !== (value ?? "")) onCommit(draft === "" ? null : draft);
    }
  };

  const toggleOption = async (id: string) => {
    if (property.type === "select") {
      onCommit(selected[0] === id ? null : id);
      editing = false;
    } else {
      onCommit(selected.includes(id) ? selected.filter((s) => s !== id) : [...selected, id]);
    }
  };

  const createOption = async () => {
    const name = optionQuery.trim();
    if (!name) return;
    const option = await onAddOption(name);
    optionQuery = "";
    if (option) await toggleOption(option.id);
  };

  const toggleRelation = (id: string) => onCommit(selected.includes(id) ? selected.filter((s) => s !== id) : [...selected, id]);

  const colorFor = (o: SelectOption, i: number) => o.color ?? OPTION_COLORS[i % OPTION_COLORS.length];

  onMount(() => {
    const onDocClick = (e: MouseEvent) => {
      if (editing && root && !root.contains(e.target as Node)) commit();
    };
    document.addEventListener("mousedown", onDocClick);
    return () => document.removeEventListener("mousedown", onDocClick);
  });

  const onKey = (e: KeyboardEvent) => {
    if (e.key === "Enter") commit();
    if (e.key === "Escape") editing = false;
  };
</script>

<div class="cell" class:compact bind:this={root}>
  {#if property.type === "checkbox"}
    <input
      type="checkbox"
      checked={value === true}
      disabled={readOnly}
      aria-label={property.name}
      on:change={(e) => onCommit(e.currentTarget.checked)}
    />
  {:else if editing && (property.type === "select" || property.type === "multi_select")}
    <div class="popover options" role="listbox">
      <input class="input" bind:this={input} bind:value={optionQuery} placeholder="Search or create…" on:keydown={(e) => e.key === "Enter" && createOption()} />
      {#each options.filter((o) => o.name.toLowerCase().includes(optionQuery.toLowerCase())) as option, i (option.id)}
        <button class="menu-item" on:click={() => toggleOption(option.id)}>
          <span class="tag" style={tagStyle(colorFor(option, i))}>{option.name}</span>
          {#if selected.includes(option.id)}<span class="check">✓</span>{/if}
        </button>
      {/each}
      {#if optionQuery.trim() && !options.some((o) => o.name.toLowerCase() === optionQuery.trim().toLowerCase())}
        <button class="menu-item" on:click={createOption}>Create <span class="tag">{optionQuery.trim()}</span></button>
      {/if}
      <button class="menu-item faint" on:click={() => (editing = false)}>Done</button>
    </div>
    <span class="value">{display}</span>
  {:else if editing && property.type === "relation"}
    <div class="popover options">
      <input class="input" bind:this={input} bind:value={optionQuery} placeholder="Find entries…" />
      {#each relationOptions.filter((o) => o.title.toLowerCase().includes(optionQuery.toLowerCase())).slice(0, 30) as option (option.id)}
        <button class="menu-item" on:click={() => toggleRelation(option.id)}>
          {option.title}
          {#if selected.includes(option.id)}<span class="check">✓</span>{/if}
        </button>
      {:else}
        <div class="faint pad">No entries</div>
      {/each}
      <button class="menu-item faint" on:click={() => (editing = false)}>Done</button>
    </div>
    <span class="value">{display}</span>
  {:else if editing && property.type === "user"}
    <select class="input" on:change={(e) => { onCommit(e.currentTarget.value || null); editing = false; }} on:blur={() => (editing = false)}>
      <option value="">—</option>
      {#each members as m (m.userId)}
        <option value={m.userId} selected={m.userId === value}>{m.name ?? m.email}</option>
      {/each}
    </select>
  {:else if editing}
    <input
      class="input inline"
      bind:this={input}
      value={draft}
      on:input={(e) => (draft = e.currentTarget.value)}
      type={property.type === "number" ? "number" : property.type === "date" ? "date" : property.type === "url" ? "url" : "text"}
      aria-label={property.name}
      on:keydown={onKey}
      on:blur={commit}
    />
  {:else}
    <button class="display" class:readonly={readOnly} on:click={start} aria-label="Edit {property.name}">
      {#if property.type === "select" || property.type === "multi_select"}
        {#each selected as id (id)}
          {@const idx = options.findIndex((o) => o.id === id)}
          {#if idx !== -1}<span class="tag" style={tagStyle(colorFor(options[idx], idx))}>{options[idx].name}</span>{/if}
        {/each}
      {:else if property.type === "url" && typeof value === "string" && value}
        <a href={value} target="_blank" rel="noopener noreferrer" on:click|stopPropagation>{value}</a>
      {:else if property.type === "relation"}
        {#each selected as id (id)}
          <span class="tag">↗ {relationOptions.find((o) => o.id === id)?.title ?? "…"}</span>
        {/each}
      {:else if property.type === "user"}
        {@const m = members.find((mm) => mm.userId === value)}
        {#if m}<span class="tag">👤 {m.name ?? m.email}</span>{/if}
      {:else}
        {display}
      {/if}
    </button>
  {/if}
</div>

<style>
  .cell {
    position: relative;
    min-height: 30px;
    display: flex;
    align-items: center;
    width: 100%;
  }
  .display {
    border: none;
    background: transparent;
    text-align: left;
    width: 100%;
    min-height: 30px;
    padding: 4px 8px;
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    align-items: center;
    font-size: 14px;
    overflow: hidden;
  }
  .compact .display {
    padding: 0;
    min-height: 22px;
  }
  .display.readonly {
    cursor: default;
  }
  .display a {
    color: var(--text);
    text-decoration: underline;
    text-decoration-color: var(--text-faint);
  }
  .input.inline {
    border-radius: 0;
    height: 100%;
    min-height: 30px;
  }
  .options {
    top: 0;
    left: 0;
    width: 240px;
    max-height: 280px;
    overflow: auto;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .check {
    margin-left: auto;
    color: var(--accent);
  }
  .value {
    padding: 4px 8px;
    font-size: 14px;
  }
  .pad {
    padding: 6px 8px;
    font-size: 13px;
  }
  input[type="checkbox"] {
    margin: 0 8px;
    width: 16px;
    height: 16px;
  }
</style>
