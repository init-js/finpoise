<script lang="ts">
  import type { Account, Position, Inventory, Action } from "./inventory";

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
    ticker = $state(""),
    quantity = $state("");
  let latest = $derived(inventory.dates[inventory.dates.length - 1]);
  let instrument = $derived(
    inventory.portfolio.instruments.find((i) => i.ticker === ticker),
  );

  function rows(a: Account) {
    return inventory.positions.filter((p) => p.account.id === a.id);
  }

  function available(a: Account) {
    return inventory.portfolio.instruments.filter(
      (i) => !rows(a).some((p) => p.instrument.ticker === i.ticker),
    );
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
    ticker = p?.instrument.ticker ?? available(a)[0].ticker;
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
      action =
        mode === "remove"
          ? { action: "remove", account_id, ticker }
          : { action: "set", account_id, ticker, quantity };
    } else return;
    if (await save(action)) dialog.close();
  }
</script>

{#if visible}
  <section class="editor">
    <div class="heading">
      <div>
        <h2>Inventory · #{inventory.index + 1}</h2>
        <small
          >Use synthetic data only. Changes stay in memory until the server
          restarts.</small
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
            disabled={loading || !available(a).length}
            onclick={() => holding(a)}>Add holding</button
          >
        </div>
        {#each rows(a) as p (p.instrument.ticker)}
          <div class="row">
            <div>
              <strong>{p.instrument.name}</strong><small
                >{p.instrument.ticker} · {p.instrument.currency}</small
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
        {#if mode === "add"}
          <label
            >Instrument<select bind:value={ticker}
              >{#each available(account) as i}<option value={i.ticker}
                  >{i.name} ({i.currency})</option
                >{/each}</select
            ></label
          >
        {:else}<span>{instrument?.name} · {instrument?.currency}</span>{/if}
        {#if mode !== "remove"}
          <label
            >{instrument?.method === "quote"
              ? "Quantity"
              : "Balance (" + instrument?.currency + ")"}<input
              inputmode="decimal"
              required
              bind:value={quantity}
            /></label
          >
        {:else}<p>This removes the holding from this snapshot only.</p>{/if}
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
      <button disabled={loading}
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
