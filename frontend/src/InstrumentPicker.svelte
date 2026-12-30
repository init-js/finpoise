<script lang="ts">
  import { tick, onMount } from "svelte";
  import {
    instrumentId,
    provenance,
    type Instrument,
    type Position,
  } from "./inventory";
  import { authorized } from "./session";

  let {
    local,
    held,
    pick,
    create,
  }: {
    local: Instrument[];
    held: Map<string, Position>;
    pick: (item: Instrument) => void;
    create: (symbol: string) => void;
  } = $props();
  let input: HTMLInputElement;
  let query = $state("");
  let open = $state(true);
  let remote = $state<Instrument[]>([]);
  let pending = $state(false);
  let unavailable = $state(false);
  let active = $state(-1);
  let term = $derived(query.trim().toLowerCase());
  let matches = $derived.by(() => {
    const choices = new Map<string, Instrument>();
    for (const item of local) {
      const id = instrumentId(item);
      if (choices.has(id)) continue;
      if (
        !item.ticker.toLowerCase().startsWith(term) &&
        !item.name.toLowerCase().includes(term) &&
        !(
          item.origin.source === "catalogue" &&
          item.origin.alias.toLowerCase().startsWith(term)
        )
      )
        continue;
      choices.set(id, item);
    }
    for (const item of remote) {
      const id = instrumentId(item);
      if (!choices.has(id)) choices.set(id, item);
    }
    function rank(item: Instrument) {
      const symbol = item.ticker.toLowerCase();
      if (
        symbol === term ||
        (item.origin.source === "catalogue" &&
          item.origin.alias.toLowerCase() === term)
      )
        return 0;
      return symbol.startsWith(term) ? 1 : 2;
    }
    return [...choices.values()].sort((a, b) => rank(a) - rank(b)).slice(0, 16);
  });

  onMount(() => input.focus());

  $effect(() => {
    const search = term;
    remote = [];
    active = -1;
    unavailable = false;
    pending = !!search;
    if (!search) return;
    const controller = new AbortController();
    const timer = setTimeout(async () => {
      try {
        const response = await authorized("/api/instruments", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ query: search }),
          signal: controller.signal,
        });
        if (!response.ok) throw new Error();
        const rows = await response.json();
        if (!controller.signal.aborted) {
          remote = rows;
          active = -1;
        }
      } catch {
        if (!controller.signal.aborted) unavailable = true;
      } finally {
        if (!controller.signal.aborted) pending = false;
      }
    }, 150);
    return () => {
      clearTimeout(timer);
      controller.abort();
    };
  });

  function keydown(e: KeyboardEvent) {
    if (e.key === "Escape" && open) {
      e.preventDefault();
      open = false;
      active = -1;
    } else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      open = true;
      const n = matches.length;
      if (!n) return;
      active =
        e.key === "ArrowDown"
          ? (active + 1) % n
          : active <= 0
            ? n - 1
            : active - 1;
      void tick().then(() =>
        document
          .getElementById("choice-" + active)
          ?.scrollIntoView({ block: "nearest" }),
      );
    } else if (e.key === "Enter" && !e.isComposing) {
      e.preventDefault();
      const index = active >= 0 ? active : 0;
      if (
        open &&
        matches[index] &&
        (active >= 0 || (!pending && term && matches.length === 1))
      )
        pick(matches[index]);
      else open = true;
    }
  }
</script>

<div class="picker">
  <label for="instrument-query">Instrument</label>
  <input
    id="instrument-query"
    bind:this={input}
    type="text"
    role="combobox"
    autocomplete="off"
    aria-autocomplete="list"
    aria-expanded={open}
    aria-controls="instrument-options"
    aria-activedescendant={active >= 0 ? "choice-" + active : undefined}
    placeholder="Search symbol or name"
    maxlength="64"
    bind:value={query}
    onfocus={() => (open = true)}
    oninput={() => (open = true)}
    onkeydown={keydown}
  />
  <div
    id="instrument-options"
    role="listbox"
    aria-label="Instruments"
    hidden={!open}
  >
    {#each matches as item, i (instrumentId(item))}
      <button
        id={"choice-" + i}
        type="button"
        tabindex="-1"
        role="option"
        aria-selected={i === active}
        onclick={() => pick(item)}
      >
        <span
          ><strong>{item.ticker}</strong><span
            class={{ custom: item.origin.source === "custom" }}
            >{provenance(item)} · {item.currency}</span
          ></span
        >
        <small>{item.name}</small>
        {#if held.has(instrumentId(item))}
          <small class="held"
            >Already held · {held.get(instrumentId(item))?.position.quantity}
            {item.method === "quote" ? "units" : item.currency} · Edit</small
          >
        {/if}
      </button>
    {/each}
  </div>
  <small role="status">
    {#if pending}Searching…{:else if unavailable}Local catalogue unavailable.
      You can still add a custom instrument.{:else if !matches.length && term}No
      available matches in this account.{:else if !term}Search by ticker or
      name, or choose a saved instrument.{/if}
  </small>
  <button class="create" type="button" onclick={() => create(query.trim())}
    >+ Create custom instrument</button
  >
</div>

<style>
  .picker {
    display: grid;
    gap: 7px;
    min-width: 0;
  }
  label {
    font-weight: 600;
  }
  input {
    font: inherit;
    width: 100%;
    min-width: 0;
    padding: 11px;
    border: 1px solid #b9cbbf;
    border-radius: 8px;
  }
  input:focus {
    outline: 2px solid #41745d;
    outline-offset: 1px;
  }
  [role="listbox"] {
    max-height: min(32vh, 255px);
    overflow: auto;
    overscroll-behavior: contain;
    border: 1px solid #dfe7e0;
    border-radius: 9px;
  }
  [role="listbox"]:empty,
  small:empty {
    display: none;
  }
  button {
    display: block;
    width: 100%;
    text-align: left;
    background: white;
    color: inherit;
    border-radius: 0;
    padding: 10px 12px;
  }
  button + button {
    border-top: 1px solid #edf1ed;
  }
  button:hover,
  button[aria-selected="true"] {
    background: #eaf3ed;
  }
  button > span {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    overflow-wrap: anywhere;
  }
  span > span {
    font-size: 12px;
    color: #496354;
  }
  .custom {
    color: #705191;
  }
  small {
    display: block;
    margin-top: 3px;
    overflow-wrap: anywhere;
  }
  .held {
    color: #295740;
    font-weight: 600;
  }
  .create {
    color: #295740;
    background: #eff5f1;
    font-weight: 600;
    border-radius: 8px;
  }
</style>
