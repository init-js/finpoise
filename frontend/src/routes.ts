export function isPublic(path: string) {
  return path === "/login" || path === "/register";
}

export function isProfile(path: string) {
  return path === "/profile" || path === "/profile/security";
}

export function portfolioRoute(path: string) {
  if (path === "/" || path === "/inventory")
    return { index: undefined, editing: path === "/inventory" };

  const match = /^\/snapshots\/([1-9]\d*)(\/inventory)?$/.exec(path);
  if (!match || !Number.isSafeInteger(Number(match[1]))) return null;
  // Snapshot numbers in the selector are one-based. The API uses zero-based indices.
  return { index: Number(match[1]) - 1, editing: !!match[2] };
}

export function portfolioPath(index: number | undefined, editing: boolean) {
  if (index === undefined) return editing ? "/inventory" : "/";
  return `/snapshots/${index + 1}${editing ? "/inventory" : ""}`;
}

// Keep the destination in this history entry across reloads. Only accept local app routes.
export function destination(): string {
  const path = history.state?.destination;
  return typeof path === "string" && (portfolioRoute(path) || isProfile(path))
    ? path
    : "/";
}
