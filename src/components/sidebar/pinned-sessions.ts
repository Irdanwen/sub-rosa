const PINNED_AGENT_SESSION_IDS_STORAGE_KEY = "june:pinned-agent-session-ids";

export function readPinnedAgentSessionIds() {
  if (typeof window === "undefined") return new Set<string>();
  try {
    const raw = window.localStorage.getItem(PINNED_AGENT_SESSION_IDS_STORAGE_KEY);
    const parsed: unknown = raw ? JSON.parse(raw) : [];
    if (!Array.isArray(parsed)) return new Set<string>();
    return new Set(parsed.filter((id): id is string => typeof id === "string"));
  } catch {
    return new Set<string>();
  }
}

export function writePinnedAgentSessionIds(ids: ReadonlySet<string>) {
  if (typeof window === "undefined") return;
  try {
    window.localStorage.setItem(
      PINNED_AGENT_SESSION_IDS_STORAGE_KEY,
      JSON.stringify(Array.from(ids)),
    );
  } catch {
    // Private browsing / locked-down WebViews may reject storage writes.
  }
}

export function buildPinnedSessionOrderIndex(ids: ReadonlySet<string>) {
  const indexById = new Map<string, number>();
  let index = 0;
  for (const id of ids) {
    indexById.set(id, index);
    index += 1;
  }
  return indexById;
}

export function pinnedSessionOrder(indexById: ReadonlyMap<string, number>, sessionId: string) {
  return indexById.get(sessionId) ?? Number.MAX_SAFE_INTEGER;
}
