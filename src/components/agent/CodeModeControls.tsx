import "../../styles/code-review.css";
import { IconCode } from "central-icons/IconCode";
import { IconFiles } from "central-icons/IconFiles";
import { IconFolderOpen } from "central-icons/IconFolderOpen";
import { IconBookSimple } from "central-icons/IconBookSimple";
import { IconBranch } from "central-icons/IconBranch";
import { IconConsoleSimple } from "central-icons/IconConsoleSimple";
import { IconHistory } from "central-icons/IconHistory";
import { lazy, Suspense, useEffect, useState } from "react";
import {
  codeModeStartFailure,
  setCodeModeDraft,
  setCodeModeDraftPlan,
  startCodeMode,
  useCodeMode,
  useCodeModeDraft,
  useCodeModeDraftPlan,
} from "../../lib/code-mode";
import { toggleDock } from "../../lib/code/dock";
import { loadProjectFiles, releaseDraftProjectFiles } from "../../lib/code/project-commands";
import { useProjectTrust } from "../../lib/code/project-trust";
import { setActiveCodeFolder } from "../../lib/code/tool-rows";
import { messageFromError } from "../../lib/errors";
import { t } from "../../lib/i18n";
import { ProjectTrust } from "../code/ProjectTrust";
import { RunGuards } from "../code/RunGuards";
import { RunNetwork } from "../code/RunNetwork";
import { RunProvenance } from "../code/RunProvenance";
import { RunStudio } from "../code/RunStudio";
import { CodeDock } from "../code/dock/CodeDock";
import { FilesPanel } from "../code/files/FilesPanel";
import { GitPanel } from "../code/git/GitPanel";
import { ModeSwitch } from "../code/modes/ModeSwitch";
import { PlanPanel } from "../code/modes/PlanPanel";
import { WikiPanel } from "../code/wiki/WikiPanel";
import { useCodeShortcuts } from "../code/shortcuts/useCodeShortcuts";
import { CodeReviewPanel } from "./CodeReviewPanel";

const TeamPanel = lazy(() => import("../code/team/TeamPanel"));

/**
 * Code mode's two buttons in a chat's session bar (ADR-0090), shown when the
 * chat has a working folder: "Code" turns the mode on (recording where the
 * folder starts), and "Review changes" opens the panel where each changed
 * file is kept or reverted. Turning the mode off lives in the panel. While
 * the mode is on, the folder's trust (lot C3.2), the run's budget and its
 * guards' cards sit beside them (lot C1.6).
 */
export function CodeModeControls({
  sessionId,
  workingDir,
}: {
  sessionId: string;
  workingDir: string;
}) {
  const { status } = useCodeMode(sessionId);
  const [starting, setStarting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [reviewOpen, setReviewOpen] = useState(false);
  // A review of another folder (the chat's folder changed since) restarts.
  const on = status.active && status.folder === workingDir;
  // Chosen for the new chat but refused when its first message started it.
  const failure = on ? undefined : (error ?? codeModeStartFailure(sessionId) ?? null);
  // The keyboard of section 6 and its palette commands (lot C2.7).
  useCodeShortcuts({ sessionId, on, openReview: () => setReviewOpen(true) });
  // The tool rows open the files they name inside this folder (lot C2.1).
  useEffect(() => {
    if (!on) return;
    setActiveCodeFolder(workingDir);
    return () => setActiveCodeFolder(null);
  }, [on, workingDir]);

  const start = () => {
    setStarting(true);
    setError(null);
    void startCodeMode(sessionId, workingDir)
      .catch((cause) => setError(messageFromError(cause)))
      .finally(() => setStarting(false));
  };

  return (
    <>
      <button
        type="button"
        className="code-mode-toggle"
        aria-pressed={on}
        disabled={starting || on}
        title={
          failure ??
          (on
            ? t("Code mode is on: every file the assistant changes is listed for review.")
            : t("Work on the code in this folder and review every change"))
        }
        data-error={failure ? "true" : undefined}
        onClick={start}
      >
        <IconCode size={13} aria-hidden />
        {starting ? t("Starting") : t("Code")}
      </button>
      {on ? (
        <button
          type="button"
          className="code-mode-toggle"
          title={t("Review what changed in the working folder")}
          onClick={() => setReviewOpen(true)}
        >
          <IconFiles size={13} aria-hidden />
          {t("Review changes")}
        </button>
      ) : null}
      {on ? <ProjectTrust folder={workingDir} sessionId={sessionId} /> : null}
      {on ? (
        <button
          type="button"
          className="code-mode-toggle"
          title={t("Each step of the run, and a way back to any of them")}
          onClick={() => toggleDock("steps")}
        >
          <IconHistory size={13} aria-hidden />
          {t("Steps")}
        </button>
      ) : null}
      {on ? (
        <button
          type="button"
          className="code-mode-toggle"
          title={t("Your own terminal in the working folder (⌃`)")}
          onClick={() => toggleDock("terminal")}
        >
          <IconConsoleSimple size={13} aria-hidden />
          {t("Terminal")}
        </button>
      ) : null}
      {on ? (
        <button
          type="button"
          className="code-mode-toggle"
          title={t("The files of the working folder, and your editor")}
          onClick={() => toggleDock("files")}
        >
          <IconFolderOpen size={13} aria-hidden />
          {t("Files")}
        </button>
      ) : null}
      {on ? (
        <button
          type="button"
          className="code-mode-toggle"
          title={t("Your repository: stage, commit, branches, stash and the pull request")}
          onClick={() => toggleDock("git")}
        >
          <IconBranch size={13} aria-hidden />
          {t("Git")}
        </button>
      ) : null}
      {on ? (
        <button
          type="button"
          className="code-mode-toggle"
          title={t("Ask about this repository: its private wiki, with sources")}
          onClick={() => toggleDock("wiki")}
        >
          <IconBookSimple size={13} aria-hidden />
          {t("Wiki")}
        </button>
      ) : null}
      {/* The run bar (lot C2.5): its mode, its budget, its network (C4.1), its provenance (C8.2). */}
      {on ? <ModeSwitch sessionId={sessionId} /> : null}
      {on ? <RunGuards sessionId={sessionId} /> : null}
      {on ? <RunNetwork sessionId={sessionId} /> : null}
      {/* What the run asks the Studio for, priced, waiting for the person (lot C8.9). */}
      {on ? <RunStudio sessionId={sessionId} /> : null}
      {/* Its provenance journal (lot C8.2). */}
      {on ? <RunProvenance sessionId={sessionId} /> : null}
      {on ? (
        <CodeDock
          sessionId={sessionId}
          folder={workingDir}
          extraTabs={[
            { id: "files", label: t("Files"), content: <FilesPanel folder={workingDir} /> },
            { id: "plan", label: t("Plan"), content: <PlanPanel sessionId={sessionId} /> },
            { id: "git", label: t("Git"), content: <GitPanel sessionId={sessionId} /> },
            { id: "wiki", label: t("Wiki"), content: <WikiPanel sessionId={sessionId} /> },
            {
              id: "team",
              label: t("Team"),
              content: (
                <Suspense fallback={null}>
                  <TeamPanel sessionId={sessionId} />
                </Suspense>
              ),
            },
          ]}
        />
      ) : null}
      {reviewOpen ? (
        <CodeReviewPanel
          sessionId={sessionId}
          folder={workingDir}
          onClose={() => setReviewOpen(false)}
        />
      ) : null}
    </>
  );
}

/**
 * Code mode for a chat not started yet (ADR-0090): shown in the new-chat
 * composer once a working folder is chosen. The choice is held for that
 * folder and taken up when the first message creates the chat, which records
 * where the folder starts before the agent reads the message.
 */
export function NewChatCodeModeToggle({ workingDir }: { workingDir: string }) {
  const draft = useCodeModeDraft();
  const plan = useCodeModeDraftPlan();
  const on = draft === workingDir;
  return (
    <>
      {on ? <NewChatProjectFiles folder={workingDir} /> : null}
      <button
        type="button"
        className="agent-sandbox-trigger code-mode-draft-toggle"
        aria-pressed={on}
        title={
          on
            ? t(
                "This chat starts in Code mode: every file the assistant changes is listed for review.",
              )
            : t("Start this chat in Code mode on the working folder")
        }
        onClick={() => setCodeModeDraft(on ? null : workingDir)}
      >
        <IconCode size={14} aria-hidden />
        {t("Code")}
      </button>
      {on ? (
        <button
          type="button"
          className="agent-sandbox-trigger code-mode-draft-plan"
          aria-pressed={plan}
          title={t(
            "The assistant only reads and writes a plan; nothing changes until you approve it.",
          )}
          onClick={() => setCodeModeDraftPlan(!plan)}
        >
          {t("Plan first")}
        </button>
      ) : null}
    </>
  );
}

/**
 * What a trusted folder brings to the composer of a chat not started yet
 * (L18): its commands in the slash menu, as the started chat's trust chip
 * offers them. A folder not trusted yet offers nothing; the answer is asked
 * in the chat once it exists.
 */
function NewChatProjectFiles({ folder }: { folder: string }) {
  const { status } = useProjectTrust(folder, true);
  const trustedAt = status?.state === "trusted" ? status.inventory.fingerprint : null;
  useEffect(() => {
    void loadProjectFiles(folder, "", trustedAt !== null);
  }, [folder, trustedAt]);
  useEffect(() => releaseDraftProjectFiles, []);
  return null;
}
