import { test as base } from "@playwright/test";
import { execFileSync, spawn } from "node:child_process";
import { once } from "node:events";
import { DatabaseSync } from "node:sqlite";
import { mkdtemp, rm, mkdir, readFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { build } from "vite";

// Use the same SQL schema as the CLI without touching the developer's catalogue.
async function seedCatalogue(root) {
  const dir = join(root, ".local/state/finpoise");
  await mkdir(dir, { recursive: true });
  const sql = async (name) =>
    readFile(join("..", "crates/market/src/catalogue", name + ".sql"), "utf8");
  const db = new DatabaseSync(join(dir, "market.sqlite3"));
  try {
    db.exec("ATTACH DATABASE ':memory:' AS cache");
    db.exec(await sql("schema"));
    const add = db.prepare(await sql("upsert"));
    for (const [symbol, alias, exchange, currency] of [
      ["DEMO", "DEMO.TO", "TSX", "CAD"],
      ["DEMO.U", "DEMO-U.TO", "TSX", "USD"],
      ["DEMO", "DEMO.US", "NYSE", "USD"],
    ]) {
      add.run(
        exchange === "TSX" ? "TO" : "US",
        exchange,
        symbol,
        alias,
        "Synthetic Currency Fund",
        currency,
        "ETF",
        null,
      );
    }
  } finally {
    db.close();
  }
}

function buildServer() {
  const output = execFileSync(
    "cargo",
    [
      "build",
      "-p",
      "finpoise-web",
      "--bin",
      "finpoise-web",
      "--message-format=json-render-diagnostics",
    ],
    { encoding: "utf8", maxBuffer: 16 * 1024 * 1024 },
  );
  const binary = output
    .trim()
    .split("\n")
    .map((line) => JSON.parse(line))
    .find((item) => item.target?.name === "finpoise-web" && item.executable);
  if (!binary) throw new Error("Cargo did not produce finpoise-web");
  return binary.executable;
}

async function startServer(binary, root, children, uiPort) {
  const env = {
    ...process.env,
    HOME: root,
    XDG_STATE_HOME: join(root, ".local/state"),
    FINPOISE_PORT: "0",
  };
  // Never inherit a developer's profile path or expiry overrides.
  for (const name of Object.keys(env))
    if (name.startsWith("FINPOISE_") && name !== "FINPOISE_PORT")
      delete env[name];
  if (uiPort) env.FINPOISE_UI_PORT = uiPort;
  const child = spawn(binary, [], {
    cwd: root,
    env,
    stdio: ["ignore", "pipe", "inherit"],
  });
  children.push(child);
  const lines = createInterface({ input: child.stdout });
  const [line] = await Promise.race([
    once(lines, "line"),
    once(child, "exit").then(([code]) => {
      throw new Error("Finpoise exited during startup: " + code);
    }),
  ]);
  const match = line.match(
    /^Finpoise synthetic demo: (http:\/\/localhost:\d+)$/,
  );
  if (!match) throw new Error("Unexpected startup output: " + line);
  return match[1];
}

export const test = base.extend({
  app: [
    async ({}, use) => {
      const binary = buildServer();
      const root = await mkdtemp(join(tmpdir(), "finpoise-e2e-"));
      const children = [];
      try {
        await build({
          logLevel: "error",
          build: { outDir: join(root, "frontend/dist") },
        });
        await seedCatalogue(root);
        const primary = await startServer(binary, root, children);
        const secondary = await startServer(
          binary,
          root,
          children,
          new URL(primary).port,
        );
        await use({
          primary,
          secondary,
          outbox: join(root, ".local/state/finpoise/outbox"),
        });
      } finally {
        await Promise.all(
          children.map(async (child) => {
            if (
              !child.pid ||
              child.exitCode !== null ||
              child.signalCode !== null
            )
              return;
            const exited = once(child, "exit");
            child.kill();
            await exited;
          }),
        );
        await rm(root, { recursive: true, force: true });
      }
    },
    { scope: "worker", timeout: 300000 },
  ],
  authenticator: async ({ page }, use) => {
    const cdp = await page.context().newCDPSession(page);
    await cdp.send("WebAuthn.enable");
    let current;
    await use(async () => {
      if (current)
        await cdp.send("WebAuthn.removeVirtualAuthenticator", {
          authenticatorId: current,
        });
      const result = await cdp.send("WebAuthn.addVirtualAuthenticator", {
        options: {
          protocol: "ctap2",
          transport: "usb",
          hasResidentKey: true,
          hasUserVerification: true,
          isUserVerified: true,
          automaticPresenceSimulation: true,
        },
      });
      current = result.authenticatorId;
    });
    await cdp.detach();
  },
});
