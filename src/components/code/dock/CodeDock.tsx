import "../../../styles/code-dock.css";
import { IconCrossMedium } from "central-icons/IconCrossMedium";
import { type ReactNode, useEffect, useState } from "react";
import { createPortal } from "react-dom";
import {
  closeDock,
  codeSurfaceRoot,
  type DockTab,
  openDock,
  useDock,
} from "../../../lib/code/dock";
import { t } from "../../../lib/i18n";
import { PersonTerminal } from "../terminal/PersonTerminal";
import { StepRail } from "../timeline/StepRail";

/**
 * Code mode's dock (lots C2.3 and C2.4): along the bottom of the window,
 * the run's steps (the rail, at the bottom as the plan draws it) and the
 * person's terminal. It is not modal: the chat above it keeps the keyboard
 * and the mouse, its composer raised above the dock while it is open. A tab once shown stays mounted while the chat is on
 * screen, hidden when another is, so the shell lives on when the panel is
 * closed and opened again. No motion: it opens and closes at once.
 */
export function CodeDock({
  sessionId,
  folder,
  extraTabs = [],
}: {
  sessionId: string;
  folder: string;
  /** Tabs later lots add (files, plan), with their content. */
  extraTabs?: { id: DockTab; label: string; content: ReactNode }[];
}) {
  const dock = useDock();
  const [visited, setVisited] = useState<Set<DockTab>>(new Set());
  useEffect(() => {
    if (dock.open && !visited.has(dock.tab)) setVisited(new Set(visited).add(dock.tab));
  }, [dock.open, dock.tab, visited]);
  // The chat's composer moves above the dock while it is open (M-2).
  useEffect(() => {
    if (!dock.open) return;
    document.body.dataset.codeDock = "open";
    return () => {
      delete document.body.dataset.codeDock;
    };
  }, [dock.open]);
  if (!dock.open && visited.size === 0) return null;
  const tabs: { id: DockTab; label: string; content: () => ReactNode }[] = [
    {
      id: "steps",
      label: t("Steps"),
      content: () => (
        <StepRail sessionId={sessionId} rewindTo={dock.rewindTo} rewindAt={dock.rewindAt} />
      ),
    },
    { id: "terminal", label: t("Terminal"), content: () => <PersonTerminal folder={folder} /> },
    ...extraTabs.map((tab) => ({ ...tab, content: () => tab.content })),
  ];
  const current = tabs.find((tab) => tab.id === dock.tab) ?? tabs[0];
  return createPortal(
    <section className="code-dock" aria-label={t("Code mode panel")} hidden={!dock.open}>
      <div className="code-dock-bar" role="tablist" aria-label={t("Code mode panel")}>
        {tabs.map((tab) => (
          <button
            key={tab.id}
            type="button"
            role="tab"
            className="code-dock-tab"
            aria-selected={tab.id === current?.id}
            onClick={() => openDock(tab.id)}
          >
            {tab.label}
          </button>
        ))}
        <button
          type="button"
          className="code-dock-close"
          aria-label={t("Close the panel")}
          title={t("Close the panel")}
          onClick={closeDock}
        >
          <IconCrossMedium size={14} aria-hidden />
        </button>
      </div>
      {tabs
        .filter((tab) => visited.has(tab.id) || tab.id === current?.id)
        .map((tab) => (
          <div
            key={tab.id}
            className="code-dock-body"
            role="tabpanel"
            data-tab={tab.id}
            hidden={tab.id !== current?.id}
          >
            {tab.content()}
          </div>
        ))}
    </section>,
    codeSurfaceRoot(),
  );
}
