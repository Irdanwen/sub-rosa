/**
 * Destinations — one address vocabulary for everything that opens the app at
 * a particular place.
 *
 * The `subrosa://` scheme was declared in four files and handled in none: no
 * `on_open_url`, no route, not one URL in the repo. Notification taps were in
 * the same state — touching "your dictation is ready" just foregrounded
 * whatever screen you had left. Both are the same problem, so both get the
 * same answer: an address.
 *
 * Three entry points feed this module — a cold launch through the deep-link
 * plugin, a warm `onOpenUrl`, and a notification tap (the destination rides
 * in the notification's `extra.destination`, set on the Rust side) — and each
 * shell answers with its own navigation (`App.tsx` on desktop, `MobileApp` on
 * the phone). Adding a source later means calling `subscribeToDestinations`
 * nowhere new; adding a destination means one arm in `parseDestination`.
 *
 * Everything here treats the URL as untrusted: it can arrive from another app
 * on the system. Unknown or malformed addresses resolve to null and are
 * ignored — never guessed at.
 */

export const DESTINATION_SCHEME = "subrosa://";

/** The key a notification carries its destination under (mirrored in Rust). */
export const DESTINATION_EXTRA_KEY = "destination";

export type Destination =
  /** Open one note. */
  | { kind: "note"; noteId: string }
  /** Open the chat, optionally on one conversation. */
  | { kind: "chat"; sessionId?: string; query?: string }
  /** Open a custom assistant conversation with its saved permissions. */
  | { kind: "assistant"; taskId: string }
  /** Open the assistants library (the phone's Assistants tab). */
  | { kind: "assistants" }
  /** "Add to Sub Rosa" from the public catalog (ADR-0097). The id names a
   * listing on this app's own account site; the app reads it from there and
   * shows it for review. Nothing is added without a tap. */
  | { kind: "assistantImport"; listingId: string }
  /** Open the dictation surface; `start` also starts listening. Only an
   * address can ask for that: a notification tap never turns a microphone on. */
  | { kind: "dictation"; start?: boolean }
  /** A request from an iPhone Shortcuts action. The id names a manifest the
   * app's own intent wrote in the app group inbox; Rust reads and validates
   * it (`intent_inbox`). Only a manifest can ask for a message to be sent. */
  | { kind: "intent"; intentId: string }
  /** Open Studio; with `retouch`, a retouch session on that version. */
  | { kind: "studio"; retouch?: { rootId: string; versionId: string } }
  /** Start a recording. */
  | { kind: "record" }
  /** The Today view: the daily brief and the results waiting for review
   * (ADR-0091). */
  | { kind: "today" }
  /** A code run another device runs (lot C6.3): what its "waiting for your
   * answer" or "ready to review" notification opens. */
  | { kind: "code"; runId: string }
  /** Fetch a link and turn it into a note (ADR-0028). The one destination
   * that carries a payload from outside the app, so its URL is validated
   * here and again by the Rust side before a single byte is fetched. */
  | { kind: "import"; url: string }
  /** Something shared in from another app through the share sheet: the id
   * names a manifest the extension wrote in the app group inbox, and the
   * Rust side reads and validates it before anything is made (ADR-0048). */
  | { kind: "share"; itemId: string }
  /** The end of a sign-in that started in the app. The Rust side spends the
   * return code the link carries; what reaches here is only "show them their
   * account", deliberately without the query. */
  | { kind: "account" }
  /** Back from Carpe Diem's pay page. The payment itself is confirmed by the
   * balance, never by this link: it only says "look again now". */
  | { kind: "credits" };

/** App-generated ids (notes, sessions) are opaque tokens, never paths. */
const ID_RE = /^[\w-]{1,64}$/;
/** A code run's id, as the app mints it: `run_` and hex, never a path. */
const RUN_ID_RE = /^run_[0-9a-f]{1,64}$/;
/** Gallery ids are file names the app minted: a token and an image extension. */
const GALLERY_ID_RE = /^[\w-]{1,64}\.(png|jpe?g|webp)$/;
/** A catalog listing id: a UUID, which is all the service hands out. */
const LISTING_ID_RE = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const MAX_QUERY = 200;
const MAX_IMPORT_URL = 2048;

/**
 * Parses a `subrosa://…` address. Returns null for anything else, including
 * a known host with an unusable id — the caller then does nothing, which is
 * the correct response to an address from an untrusted source.
 */
export function parseDestination(raw: string): Destination | null {
  if (typeof raw !== "string" || !raw.toLowerCase().startsWith(DESTINATION_SCHEME)) return null;
  // `new URL` NORMALISES the path, so "note/../../etc" would arrive here as
  // "/etc" — a plausible-looking id that is not the one anyone wrote. Reject
  // traversal on the raw string first: an address we cannot read literally is
  // one we refuse, never one we resolve to our best guess.
  if (raw.includes("..")) return null;
  let url: URL;
  try {
    url = new URL(raw);
  } catch {
    return null;
  }
  // In `subrosa://note/abc`, `note` is the host and `/abc` the path — and the
  // path is at most one segment, always.
  const host = url.hostname.toLowerCase();
  const path = url.pathname;
  if (!/^\/?$|^\/[^/]*$/.test(path)) return null;
  const segment = path.replace(/^\/+/, "");
  switch (host) {
    case "note":
      return ID_RE.test(segment) ? { kind: "note", noteId: segment } : null;
    case "chat": {
      const query = url.searchParams.get("q")?.trim();
      // `chat/new` is a fresh chat (the widgets' "Ask"), never a session id.
      return {
        kind: "chat",
        sessionId: ID_RE.test(segment) && segment !== "new" ? segment : undefined,
        query: query ? query.slice(0, MAX_QUERY) : undefined,
      };
    }
    case "assistant": {
      // `assistant/import?id=…` is the catalog's "Add to Sub Rosa"; any other
      // segment is a conversation. The id is the only thing read from the
      // link: where the listing comes from is the app's own account site.
      if (segment === "import") {
        const listingId = url.searchParams.get("id") ?? "";
        return LISTING_ID_RE.test(listingId)
          ? { kind: "assistantImport", listingId: listingId.toLowerCase() }
          : null;
      }
      return ID_RE.test(segment) ? { kind: "assistant", taskId: segment } : null;
    }
    case "assistants":
      return segment ? null : { kind: "assistants" };
    case "dictation":
      return url.searchParams.get("start") === "1"
        ? { kind: "dictation", start: true }
        : { kind: "dictation" };
    case "intent":
      return ID_RE.test(segment) ? { kind: "intent", intentId: segment } : null;
    case "studio": {
      if (segment) return null;
      const rootId = url.searchParams.get("root") ?? "";
      const versionId = url.searchParams.get("retouch") ?? "";
      return GALLERY_ID_RE.test(rootId) && GALLERY_ID_RE.test(versionId)
        ? { kind: "studio", retouch: { rootId, versionId } }
        : { kind: "studio" };
    }
    case "record":
      return { kind: "record" };
    case "today":
      return segment ? null : { kind: "today" };
    case "share":
      return ID_RE.test(segment) ? { kind: "share", itemId: segment } : null;
    case "code":
      return RUN_ID_RE.test(segment) ? { kind: "code", runId: segment } : null;
    // `subrosa://auth/callback?request=…&code=…` finishes a sign-in. The return
    // code is spent natively and must not cross into the webview, so the query
    // is dropped here rather than carried and ignored later.
    case "auth":
      return segment === "callback" ? { kind: "account" } : null;
    case "credits":
      return segment === "return" ? { kind: "credits" } : null;
    case "import": {
      const target = url.searchParams.get("url")?.trim();
      // Only web links, and only ones short enough to be real. The Rust side
      // refuses loopback and private addresses on top of this.
      if (!target || target.length > MAX_IMPORT_URL || !/^https?:\/\//i.test(target)) return null;
      return { kind: "import", url: target };
    }
    default:
      return null;
  }
}

/** Builds an address. Used by Rust-side notifications through their own
 * mirror of this vocabulary, and by any in-app link. */
export function destinationUrl(destination: Destination): string {
  switch (destination.kind) {
    case "note":
      return `${DESTINATION_SCHEME}note/${destination.noteId}`;
    case "assistant":
      return `${DESTINATION_SCHEME}assistant/${destination.taskId}`;
    case "assistantImport":
      return `${DESTINATION_SCHEME}assistant/import?id=${destination.listingId}`;
    case "import":
      return `${DESTINATION_SCHEME}import?url=${encodeURIComponent(destination.url)}`;
    case "share":
      return `${DESTINATION_SCHEME}share/${destination.itemId}`;
    case "code":
      return `${DESTINATION_SCHEME}code/${destination.runId}`;
    case "intent":
      return `${DESTINATION_SCHEME}intent/${destination.intentId}`;
    case "dictation":
      return `${DESTINATION_SCHEME}dictation${destination.start ? "?start=1" : ""}`;
    case "chat": {
      const path = destination.sessionId ? `chat/${destination.sessionId}` : "chat";
      const query = destination.query ? `?q=${encodeURIComponent(destination.query)}` : "";
      return `${DESTINATION_SCHEME}${path}${query}`;
    }
    case "credits":
      return `${DESTINATION_SCHEME}credits/return`;
    case "studio":
      return destination.retouch
        ? `${DESTINATION_SCHEME}studio?root=${destination.retouch.rootId}&retouch=${destination.retouch.versionId}`
        : `${DESTINATION_SCHEME}studio`;
    default:
      return `${DESTINATION_SCHEME}${destination.kind}`;
  }
}

type Unsubscribe = () => void;

/**
 * Launch URLs already acted on in this webview session.
 *
 * On iOS the deep-link plugin keeps the last URL it saw for the life of the
 * process, and `getCurrent` hands it back on every call. A reload of the page
 * (switching language reloads it) would then replay it: `subrosa://record`
 * would start a second recording nobody asked for. sessionStorage survives a
 * reload and not a cold launch, which is exactly the line between the two.
 */
const HANDLED_KEY = "subrosa:handled-launch-urls";

function readHandled(): string[] {
  try {
    const parsed = JSON.parse(sessionStorage.getItem(HANDLED_KEY) ?? "[]");
    return Array.isArray(parsed) ? parsed.filter((entry) => typeof entry === "string") : [];
  } catch {
    return [];
  }
}

function markHandled(url: string) {
  try {
    const next = [...readHandled().filter((entry) => entry !== url), url].slice(-20);
    sessionStorage.setItem(HANDLED_KEY, JSON.stringify(next));
  } catch {
    // Without storage the guard is best-effort; the link still works.
  }
}

function inTauri() {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

/**
 * Wires every source of destinations to one handler. Call once per shell.
 *
 * Sources, in the order they can fire:
 * 1. the URL the app was launched with (cold start, read once);
 * 2. `onOpenUrl` for a link that arrives while the app runs;
 * 3. a notification tap, whose payload carries the address in `extra`.
 *
 * Every subscription is best-effort: a missing plugin (browser preview) or a
 * rejected permission must never keep the shell from mounting.
 */
export function subscribeToDestinations(handle: (destination: Destination) => void): Unsubscribe {
  if (!inTauri()) return () => {};
  const teardown: Unsubscribe[] = [];
  let disposed = false;

  const track = (stop: Unsubscribe) => {
    if (disposed) stop();
    else teardown.push(stop);
  };

  const dispatch = (raw: unknown) => {
    if (typeof raw !== "string") return;
    const destination = parseDestination(raw);
    if (destination) handle(destination);
  };

  // The same launch URL can reach both paths at start-up (the plugin emits it
  // and also keeps it as current); within a moment of each other, it is one
  // request, not two.
  let last = { url: "", at: 0 };
  const dispatchUrl = (raw: unknown, source: "launch" | "open") => {
    if (typeof raw !== "string") return;
    // A connector sign-in coming back carries its code: Rust spends it, and
    // the webview neither handles nor remembers it (ADR-0092).
    if (raw.toLowerCase().startsWith(`${DESTINATION_SCHEME}connector/`)) return;
    if (source === "launch" && readHandled().includes(raw)) return;
    const now = Date.now();
    if (raw === last.url && now - last.at < 2_000) return;
    last = { url: raw, at: now };
    markHandled(raw);
    dispatch(raw);
  };

  void import("@tauri-apps/plugin-deep-link")
    .then(async ({ getCurrent, onOpenUrl }) => {
      // Listen first: a URL that arrives while the launch URL is being read
      // would otherwise fall between the two.
      track(
        await onOpenUrl((urls) => {
          for (const url of urls) dispatchUrl(url, "open");
        }),
      );
      // Cold launch: the URL that started the app, if any.
      const current = await getCurrent().catch(() => null);
      for (const url of current ?? []) dispatchUrl(url, "launch");
    })
    .catch(() => {});

  void import("@tauri-apps/plugin-notification")
    .then(async ({ onAction }) => {
      // onAction hands back a PluginListener (an object with `unregister`),
      // not a bare function like the deep-link plugin does.
      // The payload is the action performed; the notification it was
      // performed on, with its `extra`, sits under `notification` (plugin 2.6
      // types what every platform already sent).
      const listener = await onAction((performed) => {
        dispatch(performed.notification?.extra?.[DESTINATION_EXTRA_KEY]);
      });
      track(() => void listener.unregister());
    })
    .catch(() => {});

  return () => {
    disposed = true;
    for (const stop of teardown.splice(0)) {
      try {
        stop();
      } catch {
        // Tearing down a listener that never attached is not an error.
      }
    }
  };
}
