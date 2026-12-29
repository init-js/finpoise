import { test as base } from "@playwright/test";
import { execFileSync, spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { build } from "vite";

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
  const env = { ...process.env, HOME: root, FINPOISE_PORT: "0" };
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
