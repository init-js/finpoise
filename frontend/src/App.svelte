<script lang="ts">
  import { onMount } from "svelte";

  type Position = {
    position: { account_id: string; ticker: string; quantity: string };
    account: { id: string; name: string; provider: string };
    instrument: {
      ticker: string;
      name: string;
      currency: string;
      class: string;
    };
    price: { price: string; source: string; observed_on: string } | null;
    fx: { rate: string; source: string; observed_on: string } | null;
    value: string | null;
    warning: string | null;
  };
  type Valuation = {
    portfolio_name: string;
    reporting_currency: string;
    valuation_on: string;
    holdings_on: string;
    holdings_source: string;
    complete: boolean;
    priced_total: string;
    positions: Position[];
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
  let accounts = $derived(
    Array.from(
      new Map(
        (data?.positions ?? []).map((p) => [p.account.id, p.account]),
      ).values(),
    ),
  );
  const palette = ["#416b60", "#a6b9a6", "#c5a381", "#808fbd", "#d5d9d2"];
  let groups = $derived.by(() => {
    const sums = new Map<string, number>();
    for (const p of data?.positions ?? [])
      if (p.value !== null)
        sums.set(
          p.instrument.class,
          (sums.get(p.instrument.class) ?? 0) + Number(p.value),
        );
    return [...sums.entries()].sort((a, b) => b[1] - a[1]);
  });
  let positiveTotal = $derived(
    groups.reduce((s, [, v]) => s + Math.max(0, v), 0),
  );
  const money = (v: string | number, currency = "CAD") =>
    new Intl.NumberFormat("en-CA", { style: "currency", currency }).format(
      Number(v),
    );
  async function refresh() {
    loading = true;
    error = "";
    try {
      const response = await fetch("/api/valuation");
      if (!response.ok) throw new Error(await response.text());
      data = (await response.json()) as Valuation;
    } catch (e) {
      error = e instanceof Error ? e.message : "Unable to load valuation";
    } finally {
      loading = false;
    }
  }
  onMount(() => {
    void refresh();
  });
</script>

<header class="topbar">
  <a class="brand" href="/"><span class="logo">fp.</span> Finpoise</a><span
    class="demo">Synthetic data · Local prototype</span
  >
</header>
<main>
  <div class="heading">
    <div>
      <p class="eyebrow">Portfolio</p>
      <h1>{data?.portfolio_name ?? "Holdings"}</h1>
    </div>
    <button onclick={refresh} disabled={loading}
      >{loading ? "Loading…" : "Refresh valuation"}</button
    >
  </div>
  {#if error}<p class="error" role="alert">{error}</p>{/if}
  {#if data}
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
        <h2>Allocation by class</h2>
        <div class="allocbar" aria-label="Positive class totals">
          {#each groups as [name, value], i}{#if value > 0}<div
                title={name}
                style:width={(positiveTotal
                  ? (value / positiveTotal) * 100
                  : 0) + "%"}
                style:background={palette[i % palette.length]}
              ></div>{/if}{/each}
        </div>
        {#each groups as [name, value], i}<div class="legend">
            <span
              ><i style:background={palette[i % palette.length]}
              ></i>{name}</span
            ><strong>{money(value)}</strong>
          </div>{/each}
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
              ><th>Instrument / Account</th><th class="number">Quantity</th><th
                class="number">Native price / source</th
              ><th class="number">FX / source</th><th class="number"
                >CAD value</th
              ></tr
            ></thead
          ><tbody>
            {#each shown as p}<tr
                ><td
                  ><strong>{p.instrument.name}</strong><small
                    >{p.position.ticker} · {p.account.name} · {p.account
                      .provider}</small
                  ></td
                ><td class="number">{p.position.quantity}</td><td class="number"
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
  {:else if loading}<p>Loading synthetic portfolio…</p>{/if}
</main>
