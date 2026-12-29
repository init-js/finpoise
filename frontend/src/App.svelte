<script lang="ts">
  import { onMount } from "svelte";
  import { destination, isProfile, isPublic, portfolioRoute } from "./routes";
  import Dashboard from "./Dashboard.svelte";
  import { headers, setProof } from "./session";

  let tabs: BroadcastChannel | undefined;
  let keys = $state<number | null>(null);
  let ready = $state(false);
  let screen = $state<"home" | "signup" | "passkey">("home");
  let email = $state("");
  let code = $state("");
  let attempts = $state(0);
  let resendAt = $state(0);
  let now = $state(Date.now());
  let wait = $derived(Math.max(0, Math.ceil((resendAt - now) / 1000)));

  $effect(() => {
    if (!request || !resendAt) return;
    const timer = setInterval(() => {
      now = Date.now();
      if (now >= resendAt) clearInterval(timer);
    }, 500);
    return () => clearInterval(timer);
  });

  let expiresIn = $state(0);
  let request = $state("");
  let addresses = $state<{ address: string; verified: boolean }[]>([]);

  function resetForm() {
    screen = "home";
    email = "";
    code = "";
    request = "";
    error = "";
    pending = undefined;
  }

  let path = $state(location.pathname);
  let profile = $derived(isProfile(path));
  let portfolio = $derived(portfolioRoute(path));

  function navigate(next: string, target?: string, replace = false) {
    if (replace) history.replaceState({ destination: target }, "", next);
    else if (location.pathname !== next)
      history.pushState({ destination: target }, "", next);
    path = next;
  }

  function syncRoute() {
    const current = location.pathname;
    if (keys && isPublic(current)) navigate(destination(), undefined, true);
    else if (!keys && !isPublic(current)) navigate("/login", current, true);
    else path = current;
    if (!keys && path === "/register" && screen !== "passkey")
      screen = "signup";
  }

  function authPage(next: "/login" | "/register") {
    resetForm();
    navigate(next, destination());
    syncRoute();
  }

  function cancelForm() {
    if (keys) resetForm();
    else authPage("/login");
  }

  let busy = $state(false);
  let elapsed = $state(0);

  $effect(() => {
    if (screen !== "passkey" || !busy) return;
    const start = performance.now();
    elapsed = 0;
    const timer = setInterval(() => {
      elapsed = Math.floor((performance.now() - start) / 1000);
    }, 1000);
    return () => clearInterval(timer);
  });

  let error = $state("");

  type Challenge = {
    flow: string;
    options: {
      publicKey: PublicKeyCredentialCreationOptionsJSON &
        PublicKeyCredentialRequestOptionsJSON;
    };
  };

  let pending = $state.raw<Challenge>();

  async function api(action: string, body: object = {}) {
    const response = await fetch("/api/auth", {
      method: "POST",
      credentials: "same-origin",
      cache: "no-store",
      headers: {
        "Content-Type": "application/json",
        ...headers(action === "status"),
      },
      body: JSON.stringify({ action, ...body }),
    });
    if (response.status === 403 && action !== "status") {
      location.reload();
      throw new Error("Session changed. Reloading…");
    }
    if (response.status === 401 && keys && action !== "status") {
      pending = undefined;
      await status();
    }
    if (response.status === 429)
      throw new Error("Please wait before requesting another code.");
    if (response.status === 401 && action === "confirm" && !keys)
      throw new Error(
        "Couldn’t confirm this code. Try again, request a new code, or sign in with an existing passkey.",
      );
    if (response.status === 400)
      throw new Error("Enter a valid email address.");
    if (!response.ok)
      throw new Error(
        "Unable to complete this request. Try again or sign in with a saved passkey.",
      );
    return response.json();
  }

  async function status() {
    const result = await api("status");
    setProof(result.csrf);
    ready = true;
    addresses = result.emails ?? [];
    keys = result.keys;
    if (!keys && profile) resetForm();
    syncRoute();
  }

  async function run(action: string) {
    error = "";
    busy = true;
    try {
      if (action === "logout") {
        await api("logout");
        setProof(null);
        tabs?.postMessage("changed");

        resetForm();
        keys = null;
        navigate("/login", undefined, true);
      } else if (action === "setup" || action === "add_email") {
        const result = await api(action, { email });
        request = result.request;
        expiresIn = result.expires_in;
        attempts = result.attempts;
        now = Date.now();
        resendAt = result.resend_after ? now + result.resend_after * 1000 : 0;
        code = "";
        return;
      } else if (action !== "status") {
        if (!window.PublicKeyCredential?.parseCreationOptionsFromJSON)
          throw new Error(
            "Use a current browser with passkey support on localhost.",
          );
        let challenge: Challenge;
        if (action === "confirm") {
          const id = request;
          if (keys) request = "";
          challenge = await api("confirm", { request: id, code: code.trim() });
          request = "";
          code = "";
          if (keys) {
            resetForm();
            await status();
            return;
          }
          screen = "passkey";
          pending = challenge;
        } else if (action === "retry") {
          if (!pending) return;
          challenge = pending;
        } else {
          challenge = pending ?? (await api(action));
          pending = undefined;
        }
        // Paint the waiting state before the OS takes focus.
        if (screen === "passkey") {
          await new Promise<void>((resolve) =>
            requestAnimationFrame(() => requestAnimationFrame(() => resolve())),
          );
        }
        const options = challenge.options.publicKey;
        const credential =
          screen === "passkey" || action === "create"
            ? await navigator.credentials.create({
                publicKey:
                  PublicKeyCredential.parseCreationOptionsFromJSON(options),
              })
            : await navigator.credentials.get({
                publicKey:
                  PublicKeyCredential.parseRequestOptionsFromJSON(options),
              });
        if (!credential) throw new Error("No passkey selected.");
        // The server consumes the challenge on finish, even on failure.
        pending = undefined;
        const result = await api("finish", {
          flow: challenge.flow,
          credential,
        });
        if (action !== "link" && action !== "create") {
          await status();
          if (!keys)
            throw new Error(
              "Couldn’t open your session. Try signing in with the saved passkey.",
            );
          tabs?.postMessage("changed");
          resetForm();
          return;
        }
        if (action === "link") pending = result;
      }
      await status();
    } catch (e) {
      error =
        e instanceof DOMException
          ? "Passkey request cancelled or unavailable. Try again with a compatible device."
          : e instanceof Error
            ? e.message
            : "Unable to connect.";
    } finally {
      busy = false;
    }
  }

  onMount(() => {
    if (location.hostname !== "localhost") {
      location.replace("http://localhost:" + location.port + location.pathname);
      return;
    }
    // Discard any bearer token left behind by the previous client.
    sessionStorage.removeItem("session");
    if ("BroadcastChannel" in window) {
      tabs = new BroadcastChannel("finpoise-session");
      tabs.onmessage = () => location.reload();
    }
    function pop() {
      if (busy) {
        location.reload();
        return;
      }
      resetForm();
      syncRoute();
    }
    window.addEventListener("popstate", pop);
    void run("status");
    return () => {
      window.removeEventListener("popstate", pop);
      tabs?.close();
    };
  });
</script>

{#snippet confirmation()}
  <form
    onsubmit={(e) => {
      e.preventDefault();
      void run("confirm");
    }}
  >
    <p>
      Read the {keys ? "confirmation token" : "six-digit code"} in the local test
      outbox. No email was sent.
    </p>
    <code>cat ~/.local/state/finpoise/outbox/{request}.txt</code>
    <label
      >Confirmation code<input
        bind:value={code}
        required
        inputmode={keys ? "text" : "numeric"}
        maxlength={keys ? 512 : 6}
        pattern={keys ? undefined : "[0-9]{6}"}
        autocomplete="one-time-code"
        disabled={busy}
      /></label
    >
    <small
      >Expires in {expiresIn % 60 === 0
        ? expiresIn / 60 + " min"
        : expiresIn + " s"}. {keys
        ? "One attempt."
        : attempts + " attempts per code."}</small
    >
    {#if !keys}
      <p>
        Once we confirm the code, your device will prompt you to save a passkey.
      </p>
    {/if}
    <button disabled={busy}
      >{busy
        ? "Checking code…"
        : keys
          ? "Confirm address"
          : "Complete registration"}</button
    >
    {#if !keys}
      <button
        type="button"
        class="secondary"
        disabled={busy || wait > 0}
        onclick={() => run("setup")}
        >{wait ? "Resend in " + wait + " s" : "Resend code"}</button
      >
    {/if}
    <button type="button" class="secondary" disabled={busy} onclick={cancelForm}
      >Cancel</button
    >
  </form>
{/snippet}
{#snippet addressForm()}
  <form
    onsubmit={(e) => {
      e.preventDefault();
      void run(keys ? "add_email" : "setup");
    }}
  >
    <label
      >Email address<input
        type="email"
        required
        maxlength="254"
        placeholder="alex@example.test"
        bind:value={email}
        disabled={busy || !!pending}
      /></label
    >
    <small>The code goes to the local test outbox. No email will be sent.</small
    >
    <button disabled={busy || !!pending} class={keys ? "secondary" : ""}
      >Request demo code</button
    >
  </form>
{/snippet}
<header class="topbar">
  <a class="brand" href="/"><span class="logo">fp.</span> Finpoise</a>
  <span class="demo">Synthetic data · Local prototype</span>
  {#if keys}
    <button
      class="avatar"
      aria-label="Profile and security"
      aria-pressed={profile}
      disabled={busy}
      onclick={() => {
        resetForm();
        if (profile) navigate(destination());
        else navigate("/profile", path);
      }}
    >
      <svg
        width="20"
        height="20"
        viewBox="0 0 24 24"
        fill="none"
        stroke="currentColor"
        stroke-width="1.7"
        aria-hidden="true"
        ><circle cx="12" cy="8" r="4" /><path d="M4 21a8 8 0 0 1 16 0" /></svg
      >
    </button>
  {/if}
</header>
{#if keys && !profile}
  {#if portfolio}
    {#key portfolio.index}
      <Dashboard
        index={portfolio.index}
        editing={portfolio.editing}
        {navigate}
      />
    {/key}
  {:else}
    <main>
      <p role="alert">Unknown snapshot. <a href="/">Open overview</a></p>
    </main>
  {/if}
{:else}
  <main>
    <section class="access">
      {#if keys}
        <p class="eyebrow">Profile</p>
        <h1>Security</h1>
        <h2>Email addresses</h2>
        {#each addresses as entry}
          <div class="address">
            <span>{entry.address}</span><small
              >{entry.verified ? "Verified" : "Unverified"}</small
            >
          </div>
        {/each}
        {#if request}{@render confirmation()}{:else}{@render addressForm()}{/if}
        <h2>Passkeys</h2>
        <p>
          {keys}
          {keys === 1 ? "passkey" : "passkeys"} linked to this profile.
        </p>
        <p>
          {pending
            ? "Choose a different device or password manager to save your new passkey."
            : "Verify an existing passkey first. Keep a backup so you can still sign in if you lose a device."}
        </p>
        <button
          disabled={busy || !!request}
          onclick={() => run(pending ? "create" : "link")}
          >{pending ? "Create another passkey" : "Add a passkey"}</button
        >
        <button disabled={busy} class="secondary" onclick={() => run("logout")}
          >Sign out</button
        >
      {:else if ready}
        <p class="eyebrow">Local workspace</p>
        {#if request}
          <h1>Confirm your address</h1>
          {@render confirmation()}
        {:else if screen === "passkey"}
          {#if busy}
            <div role="status" aria-live="polite">
              <div class="progress" aria-hidden="true">
                <div class="spinner"></div>
                <small
                  >{pending ? "Waiting for your device" : "Signing you in"} · {elapsed}s</small
                >
              </div>
              {#if pending}
                <h1>Save your passkey</h1>
                <p>
                  Code accepted. Follow the prompt on your device to finish
                  registration. It may take a few seconds to appear.
                </p>
              {:else}
                <h1>Finishing registration…</h1>
                <p>Keep this tab open while we sign you in.</p>
              {/if}
            </div>
          {:else}
            <h1>Finish registration</h1>
            {#if pending}
              <button onclick={() => run("retry")}>Try again</button>
            {/if}
            <button
              class="secondary"
              onclick={() => {
                resetForm();
                screen = "signup";
              }}>Request a new code</button
            >
            <button class="secondary" onclick={cancelForm}
              >Back to sign in</button
            >
          {/if}
        {:else if screen === "signup"}
          <h1>Create an account</h1>
          {@render addressForm()}
          <button class="secondary" disabled={busy} onclick={cancelForm}
            >Back</button
          >
        {:else}
          <h1>Welcome to Finpoise</h1>
          <p>Choose a saved passkey to open your portfolio.</p>
          <button disabled={busy} onclick={() => run("login")}
            >Sign in with a passkey</button
          >
          <button
            class="secondary"
            disabled={busy}
            onclick={() => authPage("/register")}>Create an account</button
          >
        {/if}
      {:else if !error}Connecting…
      {:else}<button onclick={() => run("status")}>Retry</button>{/if}
      {#if error}<p role="alert" class="error">{error}</p>{/if}
    </section>
  </main>
{/if}

<style>
  .progress {
    display: flex;
    align-items: center;
    gap: 12px;
    min-height: 28px;
    margin: 16px 0;
    font-variant-numeric: tabular-nums;
  }
  .spinner {
    width: 28px;
    height: 28px;
    border: 3px solid #e6eee9;
    border-top-color: #345c50;
    border-radius: 50%;
    animation: spin 1s linear infinite;
  }
  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .spinner {
      display: none;
    }
  }
  code {
    overflow-wrap: anywhere;
  }
  h2 {
    font-size: 16px;
    margin: 24px 0 8px;
  }
  .address {
    display: flex;
    justify-content: space-between;
    gap: 8px;
    overflow-wrap: anywhere;
    padding: 8px 0;
    border-bottom: 1px solid #dce2dd;
  }
  .address small {
    flex: none;
  }
  label {
    display: block;
    margin-top: 20px;
    font-weight: 600;
  }
  input {
    display: block;
    width: 100%;
    margin: 6px 0;
    padding: 12px;
    border: 1px solid #ccd6cf;
    border-radius: 8px;
    font: inherit;
    font-weight: 400;
  }
  .eyebrow {
    overflow-wrap: anywhere;
  }

  .access {
    max-width: 440px;
    margin: 8vh auto;
    padding: 32px;
    border-radius: 20px;
    background: #fff;
    border: 1px solid #dce2dd;
    line-height: 1.55;
  }
  .access button {
    width: 100%;
    margin-top: 12px;
  }
  .secondary,
  .avatar {
    background: #e6eee9;
    color: #345c50;
  }
  .avatar {
    border-radius: 50%;
    padding: 10px;
    display: grid;
    place-items: center;
  }
  @media (max-width: 540px) {
    .demo {
      display: none;
    }
  }
</style>
