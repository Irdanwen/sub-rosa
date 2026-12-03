import type { HermesSessionInfo } from "../../lib/tauri";

export const SIDEBAR_DEV_STATES_EVENT = "june:sidebar:dev-states";
export const SIDEBAR_DEV_SESSION_IDS = {
  selected: "sidebar-state-selected",
  working: "sidebar-state-working",
  waiting: "sidebar-state-waiting",
  unread: "sidebar-state-unread",
  recent: "sidebar-state-recent",
  older: "sidebar-state-older",
  long: "sidebar-state-long",
} as const;

export type SidebarDevStatesDetail = { show: boolean };

let sidebarDevStatesDesired = false;

/** Whether the preview of the sidebar's states was asked for. */
export function devStatesDesired(): boolean {
  return sidebarDevStatesDesired;
}

if (import.meta.env.DEV && typeof window !== "undefined") {
  (window as unknown as Record<string, unknown>).__sidebarStates = (show: boolean = true) => {
    sidebarDevStatesDesired = show;
    window.dispatchEvent(
      new CustomEvent<SidebarDevStatesDetail>(SIDEBAR_DEV_STATES_EVENT, {
        detail: { show },
      }),
    );
    return show
      ? "Sidebar state preview shown. Run __sidebarStates(false) to restore."
      : "Sidebar state preview restored.";
  };
}

export type SidebarDevStateSnapshot = {
  sessions: HermesSessionInfo[];
  selectedSessionId?: string;
  workingSessionIds: Set<string>;
  waitingSessionIds: Set<string>;
  unreadSessionIds: Set<string>;
  deletingSessionIds: Set<string>;
  pinnedSessionIds: Set<string>;
  query: string;
};

export function buildSidebarDevStateSessions(): HermesSessionInfo[] {
  const now = Date.now();
  const minutesAgo = (minutes: number) => new Date(now - minutes * 60_000).toISOString();
  const daysAgo = (days: number) => new Date(now - days * 24 * 60 * 60_000).toISOString();
  const session = (
    id: string,
    title: string,
    preview: string,
    lastActive: string,
  ): HermesSessionInfo => ({
    id,
    title,
    preview,
    source: "sidebar-dev",
    model: "dev-preview",
    started_at: lastActive,
    last_active: lastActive,
    message_count: 12,
  });

  return [
    session(
      SIDEBAR_DEV_SESSION_IDS.selected,
      "Selected session",
      "Open conversation row with selected background.",
      minutesAgo(2),
    ),
    session(
      SIDEBAR_DEV_SESSION_IDS.working,
      "Working spinner",
      "Dot spinner in the trailing timestamp slot.",
      minutesAgo(4),
    ),
    session(
      SIDEBAR_DEV_SESSION_IDS.waiting,
      "Needs you",
      "Terracotta status dot with title emphasis.",
      minutesAgo(8),
    ),
    session(
      SIDEBAR_DEV_SESSION_IDS.unread,
      "New reply",
      "Unread reply dot in the trailing status slot.",
      minutesAgo(16),
    ),
    session(
      SIDEBAR_DEV_SESSION_IDS.recent,
      "Recent timestamp",
      "Compact relative time at the right edge.",
      minutesAgo(43),
    ),
    session(
      SIDEBAR_DEV_SESSION_IDS.older,
      "Older timestamp",
      "Calendar date instead of relative time.",
      daysAgo(9),
    ),
    session(
      SIDEBAR_DEV_SESSION_IDS.long,
      "Very long session title that should truncate cleanly before the right edge state slot",
      "Exercises title ellipsis and trailing slot spacing.",
      minutesAgo(91),
    ),
  ];
}
