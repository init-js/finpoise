<script lang="ts">
  import { onMount } from "svelte";

  import { portfolioPath } from "./routes";
  import { authorized } from "./session";
  import { instrumentId, provenance } from "./inventory";
  import Editor from "./Editor.svelte";
  import type { Inventory, Action } from "./inventory";

  const dimensions = {
    class: "Asset class",
    account: "Account",
    provider: "Provider",
    instrument: "Instrument",
    currency: "Native currency",
  };

  type Dimension = keyof typeof dimensions;

  type Allocation = {
    id: string;
    label: string;
    priced_total: string;
    unpriced: number;
  };

  type Valuation = Inventory & {
    breakdowns: Record<Dimension, Allocation[]>;
    portfolio_name: string;
    reporting_currency: string;
    valuation_on: string;
    holdings_on: string;
    holdings_source: string;
    complete: boolean;
    priced_total: string;
  };

  let data = $state<Valuation | null>(null);
  let error = $state("");
  let loading = $state(false);
  let selected = $state("all");
  let shown = $derived(
    data?.positions.filter(
      (p) => selected === "all" || p.account.id === selected,
    ) ?? [],
  );
  let accounts = $derived(data?.portfolio.accounts ?? []);
  let {
    index,
    editing,
    navigate,
  }: {
    index: number | undefined;
    editing: boolean;
    navigate: (path: string) => void;
  } = $props();

  let active = false;
  let editor = $state<Editor>();
  const palette = ["#416b60", "#a6b9a6", "#c5a381", "#808fbd", "#d5d9d2"];
  let dimension = $state<Dimension>("class");
  let groups = $derived.by(() => {
    if (!data) return [];
    const groups = data.breakdowns[dimension];
    if (dimension !== "instrument") return groups;
    const instruments = new Map(
      data.portfolio.instruments.map((i) => [instrumentId(i), i]),
    );
    return groups.map((group) => {
      const item = instruments.get(group.id);
      return item && item.origin.source !== "fixture"
        ? { ...group, label: group.label + " · " + provenance(item) }
        : group;
    });
  });
  const money = (v: string | number, currency = "CAD") =>
    new Intl.NumberFormat("en-CA", { style: "currency", currency }).format(
      Number(v),
    );

  async function request(index?: number, action?: Action) {
    loading = true;
    error = "";
    try {
      const url = "/api/valuation";
      const response = action
        ? await authorized(url, {
            method: "POST",
            headers: { "Content-Type": "application/json" },
            body: JSON.stringify({
              ...action,
              revision: data?.revision,
              index: data?.index,
            }),
          })
        : await authorized(index === undefined ? url : url + "?index=" + index);
      if (!response.ok) throw new Error(await response.text());
      const next = (await response.json()) as Valuation;
      if (!next.dates)
        throw new Error("Restart the Rust server to enable snapshot editing.");
      if (next.index !== data?.index) selected = "all";
      data = next;
      return true;
    } catch (e) {
      error = e instanceof Error ? e.message : "Unable to load valuation";
      return false;
    } finally {
      loading = false;
    }
  }

  onMount(() => {
    active = true;
    void request(index);
    return () => {
      active = false;
    };
  });
</script>

<main>
  <div class="heading">
    <div>
      <p class="eyebrow">Portfolio</p>
      <h1>{data?.portfolio_name ?? "Holdings"}</h1>
    </div>
    <button onclick={() => request(data?.index ?? index)} disabled={loading}
      >{loading ? "Loading…" : "Refresh valuation"}</button
    >
  </div>
  {#if error}<p class="error" role="alert">{error}</p>{/if}
  {#if data}
    <div class="toolbar">
      <nav aria-label="Portfolio views">
        <button
          aria-pressed={!editing}
          onclick={() => navigate(portfolioPath(index, false))}>Overview</button
        >
        <button
          aria-pressed={editing}
          onclick={() => navigate(portfolioPath(index, true))}>Inventory</button
        >
      </nav>
      <label
        >Snapshot
        <select
          disabled={loading}
          value={data.index}
          onchange={(e) =>
            navigate(portfolioPath(Number(e.currentTarget.value), editing))}
        >
          {#each data.dates as date, i}
            <option value={i}
              >#{i + 1} · {date}{i === data.dates.length - 1
                ? " · Latest"
                : ""}</option
            >
          {/each}
        </select>
      </label>
      <button disabled={loading} onclick={() => editor?.copy()}
        >New snapshot</button
      >
    </div>
    <Editor
      bind:this={editor}
      inventory={data}
      visible={editing}
      {loading}
      {error}
      save={async (action) => {
        const ok = await request(undefined, action);
        if (ok && active && action.action === "copy" && data)
          navigate(portfolioPath(data.index, true));
        return ok;
      }}
    />
    {#if !editing}
      <div class="summary">
        <section class="panel hero">
          <p>{data.complete ? "Portfolio value" : "Partial priced value"}</p>
          <h2>{money(data.priced_total, data.reporting_currency)}</h2>
          <div class="meta">
            Valuation date: {data.valuation_on} · {data.reporting_currency}
          </div>
          {#if !data.complete}<p class="error">
              Some holdings could not be valued.
            </p>{/if}
        </section>
        <section class="panel allocation">
          <div class="allocation-heading">
            <h2>Allocation</h2>
            <select
              aria-label="Group portfolio allocation by"
              bind:value={dimension}
            >
              {#each Object.entries(dimensions) as [key, label]}
                <option value={key}>{label}</option>
              {/each}
            </select>
          </div>
          <div class="allocbar" aria-hidden="true">
            {#each groups as group, i}
              {#if Number(group.priced_total) > 0}
                <div
                  title={group.label}
                  style:flex-grow={Number(group.priced_total)}
                  style:background={palette[i % palette.length]}
                ></div>
              {/if}
            {/each}
          </div>
          {#each groups as group, i}
            <div class="legend">
              <span
                ><i style:background={palette[i % palette.length]}
                ></i>{group.label}</span
              >
              <strong
                >{money(group.priced_total, data.reporting_currency)}</strong
              >
            </div>
            {#if group.unpriced}
              <small class="warning"
                >{group.label} · {group.unpriced} unpriced</small
              >
            {/if}
          {/each}
          <small
            >All accounts · {data.reporting_currency}{data.complete
              ? ""
              : " · Priced holdings only"}</small
          >
        </section>
      </div>
      <section class="panel holdings">
        <div class="tableheading">
          <div>
            <h2>Holdings</h2>
            <p>Snapshot {data.holdings_on} · {data.holdings_source}</p>
          </div>
          <select aria-label="Filter by account" bind:value={selected}
            ><option value="all">All accounts</option
            >{#each accounts as account}<option value={account.id}
                >{account.name}</option
              >{/each}</select
          >
        </div>
        <div class="tablewrap">
          <table>
            <thead
              ><tr
                ><th>Instrument / Account</th><th class="number">Quantity</th
                ><th class="number">Native price / source</th><th class="number"
                  >FX / source</th
                ><th class="number">CAD value</th></tr
              ></thead
            ><tbody>
              {#each shown as p}<tr
                  ><td
                    ><strong>{p.instrument.name}</strong><small
                      >{p.instrument.ticker} · {provenance(p.instrument)} · {p
                        .account.name} · {p.account.provider}</small
                    ></td
                  ><td class="number">{p.position.quantity}</td><td
                    class="number"
                    >{#if p.price}{money(
                        p.price.price,
                        p.instrument.currency,
                      )}<small>{p.price.source} · {p.price.observed_on}</small
                      >{:else}Unavailable{/if}</td
                  ><td class="number"
                    >{#if p.fx}{p.fx.rate}<small
                        >{p.fx.source} · {p.fx.observed_on}</small
                      >{:else}Unavailable{/if}</td
                  ><td class="number"
                    ><strong>{p.value === null ? "—" : money(p.value)}</strong
                    >{#if p.warning}<small class="warning">{p.warning}</small
                      >{/if}</td
                  ></tr
                >{/each}
            </tbody>
          </table>
        </div>
      </section>
    {/if}
  {:else if loading}<p>Loading synthetic portfolio…</p>{/if}
</main>
