<script lang="ts">
  import { tick } from "svelte";
  import InstrumentPicker from "./InstrumentPicker.svelte";
  import {
    instrumentId,
    provenance,
    type Instrument,
    type Account,
    type Position,
    type Inventory,
    type Action,
    type Choice,
  } from "./inventory";

  let {
    inventory,
    visible,
    loading,
    error,
    save,
  }: {
    inventory: Inventory;
    visible: boolean;
    loading: boolean;
    error: string;
    save: (action: Action) => Promise<boolean>;
  } = $props();
  let dialog: HTMLDialogElement;
  let mode = $state<"copy" | "account" | "add" | "edit" | "remove">("copy");
  let name = $state(""),
    provider = $state(""),
    date = $state("");
  let account = $state<Account>(),
    instrument = $state<Instrument>(),
    custom = $state(false),
    symbol = $state(""),
    exchange = $state(""),
    currency = $state("CAD"),
    securityType = $state(""),
    price = $state(""),
    quantity = $state("");
  let latest = $derived(inventory.dates[inventory.dates.length - 1]);
  let existingPrice = $derived(
    instrument &&
      inventory.positions.find(
        (p) => p.position.ticker === instrumentId(instrument!),
      )?.price,
  );
  let quantityInput = $state<HTMLInputElement>();

  function rows(a: Account) {
    return inventory.positions.filter((p) => p.account.id === a.id);
  }

  let held = $derived(
    new Map((account ? rows(account) : []).map((p) => [p.position.ticker, p])),
  );

  function pick(item: Instrument) {
    const existing = held.get(instrumentId(item));
    if (existing) {
      mode = "edit";
      quantity = existing.position.quantity;
    }
    instrument = existing?.instrument ?? item;
    price = "";
    void tick().then(() => quantityInput?.focus());
  }

  function create(value: string) {
    custom = true;
    symbol = value.slice(0, 24);
    name = exchange = securityType = price = "";
    currency = "CAD";
    void tick().then(() =>
      document
        .getElementById(symbol ? "custom-name" : "custom-symbol")
        ?.focus(),
    );
  }

  function choice(): Choice | undefined {
    if (custom)
      return {
        source: "custom",
        symbol,
        name,
        exchange,
        currency,
        security_type: securityType,
      };
    if (!instrument) return;
    const id = instrumentId(instrument);
    if (
      instrument.origin.source === "catalogue" &&
      !inventory.portfolio.instruments.some((i) => instrumentId(i) === id)
    ) {
      const { exchange, alias } = instrument.origin;
      return { source: "catalogue", exchange, alias };
    }
    return { source: "existing", id };
  }

  export function copy() {
    mode = "copy";
    const today = new Date().toLocaleDateString("sv-SE");
    date = today < latest ? latest : today;
    dialog.showModal();
  }

  function addAccount() {
    name = provider = "";
    mode = "account";
    dialog.showModal();
  }

  function holding(a: Account, p?: Position) {
    account = a;
    mode = p ? "edit" : "add";
    instrument = p?.instrument;
    custom = false;
    price = "";
    quantity = p?.position.quantity ?? "";
    dialog.showModal();
  }

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    if (loading) return;
    let action: Action;
    if (mode === "copy") action = { action: "copy", date };
    else if (mode === "account")
      action = { action: "add_account", name, provider };
    else if (account) {
      const account_id = account.id;
      if (mode === "remove" && instrument)
        action = {
          action: "remove",
          account_id,
          ticker: instrumentId(instrument),
        };
      else {
        const selection = choice();
        if (!selection) return;
        action = {
          action: "holding",
          account_id,
          selection,
          quantity,
          price: price.trim() || undefined,
          editing: mode === "edit",
        };
      }
    } else return;
    if (await save(action)) dialog.close();
  }
</script>

{#if visible}
  <section class="editor">
    <div class="heading">
      <div>
        <h2>Inventory · #{inventory.index + 1}</h2>
        <small>Use synthetic data only. Changes are saved on this server.</small
        >
        {#if inventory.index < inventory.dates.length - 1}<small class="warning"
            >Editing a historical snapshot. Later copies stay unchanged.</small
          >{/if}
      </div>
      <button disabled={loading} onclick={addAccount}>Add account</button>
    </div>
    {#each inventory.portfolio.accounts as a (a.id)}
      <article class="panel">
        <div class="heading">
          <div>
            <h2>{a.name}</h2>
            <small>{a.provider} · Manual entry</small>
          </div>
          <button
            class="secondary"
            disabled={loading}
            onclick={() => holding(a)}>Add holding</button
          >
        </div>
        {#each rows(a) as p (p.position.ticker)}
          <div class="row">
            <div>
              <strong>{p.instrument.name}</strong><small
                >{p.instrument.ticker} · {p.instrument.currency} ·
                <span class={{ badge: p.instrument.origin.source === "custom" }}
                  >{provenance(p.instrument)}</span
                ></small
              >
            </div>
            <div class="number">
              {p.position.quantity}<small
                >{p.instrument.method === "quote" ? "Units" : "Balance"}</small
              >
            </div>
            <button
              class="secondary"
              disabled={loading}
              aria-label={"Edit " +
                p.instrument.name +
                " · " +
                provenance(p.instrument)}
              onclick={() => holding(a, p)}>Edit</button
            >
          </div>
        {:else}<p class="meta">
            No holdings yet. Add a security, cash balance or receivable.
          </p>
        {/each}
      </article>
    {/each}
  </section>
{/if}
<dialog
  bind:this={dialog}
  aria-labelledby="editor-title"
  onclose={() => {
    account = undefined;
    instrument = undefined;
    custom = false;
  }}
  oncancel={(e) => {
    if (loading) e.preventDefault();
  }}
>
  <form onsubmit={submit}>
    <h2 id="editor-title">
      {{
        copy: "New snapshot",
        account: "Add account",
        add: "Add holding",
        edit: "Edit holding",
        remove: "Remove holding?",
      }[mode]}
    </h2>
    {#if mode === "copy"}
      <p>
        Copy all accounts and holdings from the latest snapshot, #{inventory
          .dates.length} · {latest}.
      </p>
      <label
        >Snapshot date<input
          type="date"
          min={latest}
          bind:value={date}
          required
        /></label
      >
    {:else}
      <small
        >Snapshot #{inventory.index + 1} · {inventory.dates[inventory.index]} · Synthetic
        data only</small
      >
      {#if mode === "account"}
        <label
          >Account name<input
            required
            maxlength="64"
            placeholder="e.g. Savings or Accounts receivable"
            bind:value={name}
          /></label
        >
        <label
          >Institution (optional)<input
            maxlength="64"
            bind:value={provider}
          /></label
        >
        <small
          >Update this account manually. It can hold any available instrument.</small
        >
      {:else if account}
        <strong>{account.name}</strong>
        {#if mode === "add" && !instrument && !custom}
          <InstrumentPicker
            local={[...inventory.portfolio.instruments, ...inventory.custom]}
            {held}
            {pick}
            {create}
          />
        {:else}
          {#if mode === "add"}
            <div class="choice">
              <strong
                >{custom ? "Custom instrument" : instrument?.ticker}</strong
              >
              <button
                class="secondary"
                type="button"
                disabled={loading}
                onclick={() => {
                  instrument = undefined;
                  custom = false;
                  price = "";
                }}>Change</button
              >
            </div>
          {/if}
          {#if custom}
            <div class="fields">
              <label
                >Symbol<input
                  id="custom-symbol"
                  bind:value={symbol}
                  required
                  maxlength="24"
                /></label
              >
              <label
                >Currency<select bind:value={currency}
                  ><option>CAD</option><option>USD</option></select
                ></label
              >
            </div>
            <label
              >Instrument name<input
                id="custom-name"
                bind:value={name}
                required
                maxlength="120"
              /></label
            >
            <div class="fields">
              <label
                >Security type<input
                  placeholder="e.g. ETF"
                  bind:value={securityType}
                  required
                  maxlength="48"
                /></label
              >
              <label
                >Exchange (optional)<input
                  bind:value={exchange}
                  maxlength="32"
                /></label
              >
            </div>
          {:else if instrument}
            <div>
              {instrument.name}<small
                >{instrument.ticker} · {provenance(instrument)} · {instrument.currency}</small
              >
            </div>
          {/if}
          {#if mode !== "remove"}
            <label
              >{instrument?.method === "face_value"
                ? "Balance (" + instrument.currency + ")"
                : "Quantity"}
              <input
                bind:this={quantityInput}
                inputmode="decimal"
                required
                bind:value={quantity}
              /></label
            >
            {#if custom || instrument?.origin.source !== "fixture"}
              <label
                >Unit price ({instrument?.currency ?? currency}) · Optional
                <input
                  inputmode="decimal"
                  placeholder={existingPrice?.price ?? "Unpriced"}
                  bind:value={price}
                />
              </label>
              <small
                >{existingPrice
                  ? "Leave blank to keep " +
                    existingPrice.price +
                    " from " +
                    existingPrice.observed_on +
                    ". "
                  : ""}A manual price applies to this instrument across all
                accounts in this snapshot.</small
              >
            {/if}
          {:else}<p>This removes the holding from this snapshot only.</p>{/if}
        {/if}
      {/if}
    {/if}
    {#if error}<div role="alert" class="warning">{error}</div>{/if}
    <footer>
      {#if mode === "edit"}<button
          class="secondary warning"
          type="button"
          onclick={() => (mode = "remove")}
          disabled={loading}>Remove</button
        >{/if}
      <button
        class="secondary"
        type="button"
        disabled={loading}
        onclick={() => dialog.close()}>Cancel</button
      >
      <button disabled={loading || (mode === "add" && !instrument && !custom)}
        >{mode === "copy"
          ? "Create snapshot"
          : mode === "remove"
            ? "Confirm removal"
            : "Save"}</button
      >
    </footer>
  </form>
</dialog>

<style>
  .fields,
  .choice {
    display: flex;
    align-items: center;
    gap: 12px;
    justify-content: space-between;
  }
  .fields label {
    flex: 1;
    min-width: 0;
  }
  .badge {
    background: #f0eaf6;
    color: #674584;
    border-radius: 6px;
    padding: 2px 5px;
  }
  dialog small {
    display: block;
    margin-top: 4px;
  }
  form {
    grid-template-columns: minmax(0, 1fr);
    overflow-wrap: anywhere;
  }
  .editor {
    display: grid;
    gap: 16px;
  }
  h2,
  p {
    margin: 0;
  }
  .row,
  footer {
    display: flex;
    align-items: center;
    gap: 16px;
  }
  .row {
    border-top: 1px solid #e4e9e3;
    padding-top: 14px;
    margin-top: 14px;
  }
  .row > div:first-child {
    flex: 1;
  }
  article,
  .row > div {
    min-width: 0;
    overflow-wrap: anywhere;
  }
  button {
    flex-shrink: 0;
  }
  .secondary {
    background: #eff4ef;
    color: #345c50;
  }
  .secondary.warning {
    color: #a4432e;
    margin-right: auto;
  }
  dialog {
    border: 0;
    border-radius: 16px;
    width: min(420px, 94vw);
    padding: 24px;
    color: inherit;
  }
  dialog::backdrop {
    background: #122b2466;
  }
  form,
  label {
    display: grid;
    gap: 16px;
  }
  label {
    gap: 6px;
    font-weight: 600;
  }
  input,
  select {
    width: 100%;
    min-width: 0;
    padding: 10px;
    border: 1px solid #c6d3ca;
    border-radius: 8px;
    font: inherit;
    font-weight: 400;
  }
  footer {
    justify-content: flex-end;
    gap: 8px;
    flex-wrap: wrap;
  }
  @media (max-width: 520px) {
    .panel {
      padding: 14px;
    }
    .row {
      gap: 8px;
    }
    .heading {
      flex-wrap: wrap;
    }
  }
</style>
