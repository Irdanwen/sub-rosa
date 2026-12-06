// First, before any component module evaluates: see i18n-boot.
import "./lib/i18n-boot";
import React from "react";
import { recoverableView } from "./app/recoverable-view";
import ReactDOM from "react-dom/client";
import { Agentation } from "agentation";
import { useLocaleVersion } from "./lib/i18n-react";
import { isMobilePlatform } from "./lib/mobile";
import { installNativeContextMenuGuard } from "./lib/native-context-menu";
import { replayOnboarding } from "./lib/onboarding";
import { initTheme } from "./lib/theme";
import { initBrand } from "./lib/brand";
import "./styles/app.css";
import "./styles/states.css";
import "./styles/carpe-diem.css";
import "./styles/studio.css";
import "./styles/council.css";
import "./styles/mobile.css";
import "./styles/code-phone.css";
import "./styles/code-team.css";
import "./styles/preferences.css";

declare global {
  interface Window {
    /** Devtools-console testing hooks; not referenced by app code. */
    june?: { replayOnboarding: typeof replayOnboarding };
  }
}

// `june.replayOnboarding()` in the webview console re-runs the wizard;
// pass a step id ("permissions", "dictation-practice", ...) to land on that step.
if (import.meta.env.DEV) {
  window.june = { replayOnboarding };
}

initTheme();
initBrand();
// Mobile keeps the WebView long-press menu on editable fields: without it,
// Android has no way to paste into an input (the gate’s key field included).
installNativeContextMenuGuard({ allowEditableFields: isMobilePlatform() });
if (isMobilePlatform()) {
  // Lets mobile.css size the document to the screen before the first paint:
  // the shell renders inside it, so this cannot wait for React.
  document.documentElement.dataset.shell = "mobile";
  void import("./lib/dynamic-type").then(({ initDynamicType }) => initDynamicType());
  void import("./lib/mobile-zoom").then(({ installZoomRecovery }) => installZoomRecovery());
}

// Console driver for the agent HUD overlay window: __agentHud("demo") etc.
// from this window's devtools. Emits on the Tauri bus only, so fake demo
// sessions never leak into the sidebar or menu bar. See lib/agent-hud-demo.ts.
if (import.meta.env.DEV) {
  void import("./lib/agent-hud-demo").then(({ registerAgentHudDemo }) =>
    registerAgentHudDemo({ local: false }),
  );
  // Same pattern for the meeting-detection prompt: __meetingHud("detected")
  // drives the real dictation HUD window over the Tauri bus.
  void import("./lib/meeting-hud-demo").then(({ registerMeetingHudDemo }) =>
    registerMeetingHudDemo({ local: false }),
  );
  // __dictationHud("listening") drives the dictation pill in the same HUD
  // window over the Tauri bus.
  void import("./lib/dictation-hud-demo").then(({ registerDictationHudDemo }) =>
    registerDictationHudDemo({ local: false }),
  );
  // __recordingHud("recording") drives the recording pill (meeting-hud window)
  // over the Tauri bus. Note: that window only shows when Rust already has a
  // live recording with the main window hidden — see lib/recording-hud-demo.ts.
  void import("./lib/recording-hud-demo").then(({ registerRecordingHudDemo }) =>
    registerRecordingHudDemo({ local: false }),
  );
  // __emptyStates() forces every list view (Agents, Routines, Projects,
  // Notes, Dictation, sidebar) into its empty rendering for design work;
  // call again or __emptyStates(false) to reset. Real data is untouched.
  void import("./lib/empty-states-demo").then(({ registerEmptyStatesDemo }) =>
    registerEmptyStatesDemo(),
  );
}

// The mobile (iOS/Android) build renders its own shell: bottom tabs and push
// stacks instead of the desktop sidebar + tab strip. Same IPC, same reducer,
// same feature components underneath. Each shell is its own chunk, so the
// desktop never parses the phone's screens and the phone never parses the
// desktop's; the boot curtain covers the first paint, then a loading state
// remains visible for any longer chunk load.
const App = recoverableView(
  async () => {
    const module = await import("./app/App");
    return { default: module.App };
  },
  {
    fullScreen: true,
  },
);
const MobileApp = recoverableView(
  async () => {
    const module = await import("./app/mobile/MobileApp");
    return { default: module.MobileApp };
  },
  { fullScreen: true },
);
const Shell = isMobilePlatform() ? MobileApp : App;

// A note's generated pictures land whichever screen is showing, the note's or
// another (ADR-0177): one observer for the window, for both shells.
void import("./lib/note-illustration").then(({ observeNoteIllustrations }) =>
  observeNoteIllustrations(),
);

/** Re-mounts the shell when the language changes, so every sentence follows. */
function LocaleRoot() {
  const version = useLocaleVersion();
  return <Shell key={version} />;
}

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <LocaleRoot />
    {import.meta.env.DEV ? <Agentation /> : null}
  </React.StrictMode>,
);

// Drop the curtain painted by index.html, one frame after the shell has had a
// chance to paint over it (or show its loading state). Two frames, not zero:
// removing it in the same tick as `render` uncovers a root React has committed
// but the compositor has not
// drawn yet, which is the flash the curtain exists to prevent.
requestAnimationFrame(() =>
  requestAnimationFrame(() => {
    const boot = document.getElementById("boot");
    if (!boot) return;
    boot.setAttribute("data-leaving", "");
    boot.addEventListener("transitionend", () => boot.remove(), { once: true });
    // The transition never fires under reduced motion, and a curtain that
    // stays is worse than one that never faded.
    window.setTimeout(() => boot.remove(), 600);
  }),
);
