// ADR-0140 (addendum 2026-11-10): said once, when the stop of a sandboxed
// session left a process running. The app keeps it and tries again before
// the next sandboxed session; the person has nothing to do.
import { listen } from "@tauri-apps/api/event";
import { useEffect, useState } from "react";
import { t } from "../../lib/i18n";
import {
  JAIL_SURVIVOR_EVENT,
  dismissJailSurvivorNotice,
  jailSurvivorNotice,
} from "../../lib/jail-notice";

export function JailSurvivorNotice() {
  const [shown, setShown] = useState(false);

  useEffect(() => {
    let live = true;
    Promise.resolve()
      .then(() => jailSurvivorNotice())
      .then((pending) => {
        if (live && pending === true) setShown(true);
      })
      .catch(() => {});
    const raised = listen(JAIL_SURVIVOR_EVENT, () => {
      if (live) setShown(true);
    }).catch(() => () => {});
    return () => {
      live = false;
      void raised.then((unlisten) => unlisten()).catch(() => {});
    };
  }, []);

  if (!shown) return null;

  return (
    <div className="carpe-diem-rail-prompt" role="status">
      <span className="carpe-diem-rail-prompt-text">
        {t(
          "A process started by a sandboxed session could not be stopped. Sub Rosa will try again at the next start.",
        )}
      </span>
      <div className="carpe-diem-rail-prompt-actions">
        <button
          type="button"
          className="btn btn-secondary"
          onClick={() => {
            setShown(false);
            void dismissJailSurvivorNotice().catch(() => {});
          }}
        >
          {t("Got it")}
        </button>
      </div>
    </div>
  );
}
