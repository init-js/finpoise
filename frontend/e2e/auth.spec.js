import { expect } from "@playwright/test";
import { readFile } from "node:fs/promises";
import { join } from "node:path";
import { test } from "./fixtures.js";

const click = (page, name) =>
  page.getByRole("button", { name, exact: true }).click();

async function confirm(page, app, address, action) {
  await page.getByLabel("Email address").fill(address);
  await click(page, "Request demo code");
  const command = await page.locator("code").innerText();
  // Read only a UUID-named fixture file. Never execute the displayed command.
  const file = command.match(/\/([a-f0-9-]{36}\.txt)$/)?.[1];
  if (!file) throw new Error("Missing demo request ID");
  const mail = await readFile(join(app.outbox, file), "utf8");
  expect(mail.split("\n")[0]).toContain(address);
  const code = mail.trim().split("\n").at(-1);
  if (action === "Complete registration") {
    expect(code).toMatch(/^[0-9]{6}$/);
    const wrong = code === "000000" ? "000001" : "000000";
    await page.getByLabel("Confirmation code").fill(wrong);
    await click(page, action);
    await expect(page.getByRole("alert")).toContainText("Couldn’t confirm");
  } else {
    const [header, payload, signature] = code.split(".");
    expect(
      JSON.parse(Buffer.from(header, "base64url").toString()),
    ).toMatchObject({
      alg: "HS256",
      typ: "finpoise-confirmation+jwt",
      kid: expect.stringMatching(/^c[0-9]{6}$/),
    });
    expect(JSON.parse(Buffer.from(payload, "base64url").toString()).jti).toBe(
      file.slice(0, -4),
    );
    expect(Buffer.from(signature, "base64url")).toHaveLength(32);
  }
  await page.getByLabel("Confirmation code").fill(code);
  await click(page, action);
}

async function register(page, app, address) {
  await click(page, "Create an account");
  await confirm(page, app, address, "Complete registration");
  await expect(
    page.getByRole("button", { name: "Refresh valuation" }),
  ).toBeVisible();
}

async function addAccount(page, name) {
  await click(page, "Inventory");
  await click(page, "Add account");
  await page.getByLabel("Account name").fill(name);
  await click(page, "Save");
  await expect(page.getByRole("heading", { name })).toBeVisible();
}

test("anonymous inventory access is denied on both workers", async ({
  app,
  request,
}) => {
  for (const origin of [app.primary, app.secondary]) {
    const response = await request.get(origin + "/api/valuation");
    expect(response.status()).toBe(401);
  }
});

test("passkeys, confirmation and revocation work across workers", async ({
  page,
  app,
  authenticator,
  request,
}) => {
  // Split consecutive ceremony steps across processes.
  let next = 0;
  // Proxy the original request without turning it into a cross-origin browser fetch.
  await page.route("**/api/auth", async (route) => {
    const response = await route.fetch({
      url: [app.primary, app.secondary][next++ % 2] + "/api/auth",
    });
    if (response.ok()) expect((await response.json()).token).toBeUndefined();
    await route.fulfill({ response });
  });
  await authenticator();
  await page.goto(app.primary);
  await register(page, app, "alex@example.org");
  await addAccount(page, "Synthetic savings");
  await click(page, "Profile and security");
  await confirm(page, app, "backup@example.net", "Confirm address");
  await expect(page.getByText("backup@example.net")).toBeVisible();
  await click(page, "Add a passkey");
  await expect(
    page.getByRole("button", { name: "Create another passkey" }),
  ).toBeVisible();
  await authenticator();
  await click(page, "Create another passkey");
  await expect(page.getByText(/2\s+passkeys linked/)).toBeVisible();
  const [cookie] = await page.context().cookies(app.primary + "/api/valuation");
  expect(cookie).toMatchObject({
    httpOnly: true,
    secure: true,
    sameSite: "Strict",
    path: "/api/",
  });
  expect(
    await page.evaluate(() => sessionStorage.getItem("session")),
  ).toBeNull();
  const headers = { Cookie: cookie.name + "=" + cookie.value };
  const tab = await page.context().newPage();
  await tab.goto(app.primary);
  await expect(
    tab.getByRole("button", { name: "Refresh valuation" }),
  ).toBeVisible();
  const status = async (origin) =>
    (await request.get(origin + "/api/valuation", { headers })).status();
  const saved = await request.get(app.secondary + "/api/valuation", {
    headers,
  });
  expect(saved.status()).toBe(200);
  expect((await saved.json()).portfolio.accounts).toContainEqual(
    expect.objectContaining({ name: "Synthetic savings" }),
  );
  await click(page, "Sign out");
  await expect(
    page.getByRole("button", { name: "Sign in with a passkey" }),
  ).toBeVisible();
  await expect(
    tab.getByRole("button", { name: "Sign in with a passkey" }),
  ).toBeVisible();
  expect(
    await page.context().cookies(app.primary + "/api/valuation"),
  ).toHaveLength(0);
  await tab.close();
  for (const origin of [app.primary, app.secondary])
    expect(await status(origin)).toBe(401);
  await click(page, "Sign in with a passkey");
  await click(page, "Inventory");
  await expect(
    page.getByRole("heading", { name: "Synthetic savings" }),
  ).toBeVisible();
});

test("a second profile starts with an independent inventory", async ({
  page,
  app,
  authenticator,
}) => {
  await authenticator();
  await page.goto(app.primary);
  await register(page, app, "first@example.test");
  await addAccount(page, "First profile only");
  await click(page, "Profile and security");
  await click(page, "Sign out");
  await authenticator();
  await register(page, app, "second@example.test");
  await click(page, "Inventory");
  await expect(page.getByRole("button", { name: "Add account" })).toBeVisible();
  await expect(
    page.getByRole("heading", { name: "First profile only" }),
  ).toHaveCount(0);
});

test("cookie writes require the current session proof and exact origin", async ({
  page,
  app,
  authenticator,
}) => {
  await authenticator();
  await page.goto(app.primary);
  await register(page, app, "csrf@example.test");
  const client = page.context().request;
  const auth = app.primary + "/api/auth";
  const origin = { Origin: app.primary };
  const marker = "X-Finpoise-CSRF";
  const bootstrap = await client.post(auth, {
    headers: { ...origin, [marker]: "bootstrap" },
    data: { action: "status" },
  });
  const { csrf } = await bootstrap.json();
  expect(csrf).toBeTruthy();
  for (const headers of [
    origin,
    { ...origin, [marker]: "bootstrap" },
    { ...origin, [marker]: "incorrect" },
    { [marker]: csrf },
    { Origin: app.secondary, [marker]: csrf },
    { ...origin, [marker]: csrf, "Sec-Fetch-Site": "cross-site" },
  ]) {
    const logout = await client.post(auth, {
      headers,
      data: { action: "logout" },
    });
    expect(logout.status()).toBe(403);
    const edit = await client.post(app.primary + "/api/valuation", {
      headers,
      data: { action: "add_account", name: "Rejected", revision: 0, index: 0 },
    });
    expect(edit.status()).toBe(403);
  }
  const other = await page.context().newPage();
  await other.goto(app.secondary + "/api/valuation");
  const rejected = await other.evaluate(async (url) => {
    try {
      await fetch(url, {
        method: "POST",
        credentials: "include",
        headers: {
          "Content-Type": "application/json",
          "X-Finpoise-CSRF": "bootstrap",
        },
        body: JSON.stringify({ action: "logout" }),
      });
      return false;
    } catch (e) {
      return e instanceof TypeError;
    }
  }, auth);
  expect(rejected).toBe(true);
  const view = await client.get(app.primary + "/api/valuation");
  expect(view.status()).toBe(200);
  expect((await view.json()).revision).toBe(0);
});

test("the browser uses cookies alone and mixed credentials fail closed", async ({
  app,
  page,
  authenticator,
  request,
}) => {
  const apiRequests = [];
  page.on("request", (req) => {
    if (new URL(req.url()).pathname.startsWith("/api/")) apiRequests.push(req);
  });
  await authenticator();
  await page.goto(app.primary);
  await register(page, app, "cookie-only@example.test");
  await addAccount(page, "Cookie profile");
  for (const req of apiRequests)
    expect(await req.headerValue("authorization")).toBeNull();

  const url = app.primary + "/api/valuation";
  const headers = { Authorization: "Bearer invalid" };
  const client = page.context().request;
  expect((await request.get(url, { headers })).status()).toBe(401);
  expect((await client.get(url, { headers })).status()).toBe(400);
  const mixed = await client.post(app.primary + "/api/auth", {
    headers: {
      ...headers,
      Origin: app.primary,
      "X-Finpoise-CSRF": "bootstrap",
    },
    data: { action: "status" },
  });
  expect(mixed.status()).toBe(400);
  expect((await client.get(url)).status()).toBe(200);
});

test("registration stays visible while the device prompt is pending and can retry cancellation", async ({
  app,
  page,
  authenticator,
}) => {
  await authenticator();
  await page.goto(app.primary);
  await click(page, "Create an account");
  // Hold only the first prompt. Retrying uses the real virtual authenticator.
  await page.evaluate(() => {
    const create = navigator.credentials.create.bind(navigator.credentials);
    navigator.credentials.create = () =>
      new Promise((_, reject) => {
        window.cancelPrompt = () => {
          navigator.credentials.create = create;
          reject(new DOMException("Cancelled", "NotAllowedError"));
        };
      });
  });
  await confirm(page, app, "waiting@example.test", "Complete registration");
  await expect(page.getByRole("status")).toContainText("Save your passkey");
  await expect(
    page.getByRole("button", { name: "Sign in with a passkey" }),
  ).toHaveCount(0);
  const spinner = page.locator(".spinner");
  const rotation = () =>
    spinner.evaluate((el) => getComputedStyle(el).transform);
  const initial = await rotation();
  await expect.poll(rotation).not.toBe(initial);
  await page.emulateMedia({ reducedMotion: "reduce" });
  await expect(spinner).toBeHidden();
  const progress = page.getByText(/Waiting for your device/);
  await expect(progress).toBeVisible();
  await expect(progress).not.toHaveText(await progress.innerText());
  await page.evaluate(() => window.cancelPrompt());
  await expect(page.getByRole("alert")).toContainText("cancelled");
  await click(page, "Try again");
  await expect(
    page.getByRole("button", { name: "Refresh valuation" }),
  ).toBeVisible();
});

test("snapshot links survive registration, reload, history and passkey sign-in", async ({
  page,
  app,
  authenticator,
  request,
}) => {
  const url = (path) => app.primary + path;
  await authenticator();
  await page.goto(url("/snapshots/1/inventory"));
  await expect(page).toHaveURL(url("/login"));
  await click(page, "Create an account");
  await expect(page).toHaveURL(url("/register"));
  await page.reload();
  await confirm(page, app, "routes@example.test", "Complete registration");
  await expect(page).toHaveURL(url("/snapshots/1/inventory"));
  await expect(page.getByText("Inventory · #1")).toBeVisible();
  await click(page, "Overview");
  await expect(page).toHaveURL(url("/snapshots/1"));
  await click(page, "New snapshot");
  await click(page, "Create snapshot");
  await expect(page).toHaveURL(url("/snapshots/2/inventory"));
  await expect(page.getByText("Inventory · #2")).toBeVisible();
  await page.getByRole("combobox", { name: "Snapshot" }).selectOption("0");
  await expect(page).toHaveURL(url("/snapshots/1/inventory"));
  await page.reload();
  await expect(page.getByText("Inventory · #1")).toBeVisible();
  await page.goBack();
  await expect(page.getByText("Inventory · #2")).toBeVisible();
  await page.goForward();
  await expect(page.getByText("Inventory · #1")).toBeVisible();
  await click(page, "Profile and security");
  await expect(page).toHaveURL(url("/profile"));
  await page.reload();
  await click(page, "Profile and security");
  await expect(page).toHaveURL(url("/snapshots/1/inventory"));
  await page.goto(url("/inventory"));
  await expect(page.getByText("Inventory · #2")).toBeVisible();
  await click(page, "Overview");
  await expect(page).toHaveURL(url("/"));
  await page.goto(url("/profile/security"));
  await click(page, "Sign out");
  await expect(page).toHaveURL(url("/login"));
  await page.goto(url("/snapshots/1"));
  await click(page, "Sign in with a passkey");
  await expect(page).toHaveURL(url("/snapshots/1"));
  await expect(page.getByRole("combobox", { name: "Snapshot" })).toHaveValue(
    "0",
  );
  await page.goto(url("/snapshots/77"));
  await expect(page.getByRole("alert")).toContainText("Unknown snapshot");
  await page.goto(url("/snapshots/0"));
  await expect(page.getByRole("alert")).toContainText("Unknown snapshot");
  for (const path of ["/api/unknown", "/assets/missing.js", "/unrecognized"]) {
    expect((await request.get(url(path))).status()).toBe(404);
  }
});

test("holding picker resolves listings, keyboard selection and private symbols independently", async ({
  page,
  app,
  authenticator,
  request,
}) => {
  const anonymous = await request.post(app.primary + "/api/instruments", {
    data: { query: "DEMO" },
  });
  expect([401, 403]).toContain(anonymous.status());
  await authenticator();
  await page.goto(app.primary);
  await register(page, app, "picker@example.test");
  await addAccount(page, "Picker account");
  const account = page
    .getByRole("article")
    .filter({ hasText: "Picker account" });
  const add = () =>
    account.getByRole("button", { name: "Add holding" }).click();
  const field = page.getByRole("combobox", { name: "Instrument" });
  const dialog = page.getByRole("dialog");
  async function save(qty, price) {
    await dialog.getByLabel("Quantity").fill(qty);
    await dialog.getByLabel(/Unit price/).fill(price);
    await click(page, "Save");
    await expect(dialog).not.toBeVisible();
  }
  await add();
  await field.fill("demo-u.to");
  await expect(
    page.getByRole("option", { name: /DEMO.U TSX · USD/ }),
  ).toBeVisible();
  await field.press("ArrowDown");
  await field.press("Enter");
  await save("2.5", "");
  await add();
  await field.fill("demo");
  await expect(page.getByRole("option", { name: /DEMO NYSE/ })).toBeVisible();
  const held = page.getByRole("option", { name: /DEMO.U TSX/ });
  await expect(held).toContainText("Already held · 2.5 units · Edit");
  await held.click();
  await expect(dialog).toHaveAccessibleName("Edit holding");
  await expect(dialog.getByLabel("Quantity")).toHaveValue("2.5");
  await save("2.5", "10");
  await expect(account.getByText("Synthetic Currency Fund")).toHaveCount(1);
  await add();
  await field.fill("demo");
  await page.getByRole("option", { name: /DEMO TSX/ }).click();
  await save("4", "9");
  await add();
  await field.fill("DEMO");
  await dialog.getByRole("button", { name: /Create custom/ }).click();
  await page.getByLabel("Instrument name").fill("Private fixture");
  await page.getByLabel("Security type").fill("Private equity");
  await save("2", "100");
  await page.reload();
  await expect(account.getByText("Private fixture")).toBeVisible();
  await expect(account.getByText("Custom")).toBeVisible();
  await click(page, "Overview");
  await expect(page.getByText(/10,271.00/).first()).toBeVisible();
  await click(page, "Inventory");
  await page.getByRole("button", { name: "Add holding" }).first().click();
  await field.fill("private fixture");
  await page.getByRole("option", { name: /DEMO Custom/ }).click();
  await save("1", "");
  await expect(page.getByText("Private fixture")).toHaveCount(2);
  await page.route("**/api/instruments", (route) =>
    route.fulfill({ status: 503 }),
  );
  await add();
  await field.fill("Canadian cash");
  await expect(dialog.getByRole("status")).toContainText("unavailable");
  await dialog.getByRole("option", { name: /Canadian cash/ }).click();
  await dialog.getByLabel("Balance (CAD)").fill("25");
  await click(page, "Save");
  await expect(account.getByText("Canadian cash")).toBeVisible();
  await account.getByRole("button", { name: /Edit Canadian cash/ }).click();
  await click(page, "Remove");
  await click(page, "Confirm removal");
  await expect(account.getByText("Canadian cash")).toHaveCount(0);
});
