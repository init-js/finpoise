// Per-tab proof for writes. The browser manages the session cookie.
let proof: string | null = null;

export function setProof(value: string | null) {
  proof = value;
}

export function headers(bootstrap = false): Record<string, string> {
  return {
    "X-Finpoise-CSRF": bootstrap ? "bootstrap" : (proof ?? "bootstrap"),
  };
}

export async function authorized(url: string, init?: RequestInit) {
  const response = await fetch(url, {
    ...init,
    headers: { ...init?.headers, ...headers() },
    credentials: "same-origin",
    cache: "no-store",
  });
  // A different tab may have switched profiles. Never replay a stale edit.
  if (response.status === 401 || response.status === 403) location.reload();
  return response;
}
