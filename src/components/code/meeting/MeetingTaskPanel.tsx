import { IconCode } from "central-icons/IconCode";
import { IconTrashCan } from "central-icons/IconTrashCan";
import { open as openFileDialog } from "@tauri-apps/plugin-dialog";
import { useCallback, useEffect, useRef, useState } from "react";
import { AGENT_OPEN_EVENT } from "../../../lib/agent-events";
import { recentWorkingDirs, workingDirDisplayName } from "../../../lib/agent-session-working-dir";
import {
  acceptMeetingSpec,
  handOffMeetingTask,
  type MeetingBlock,
  type MeetingSetAside,
  type MeetingSpec,
  type MeetingTask,
  meetingSpecIsEmpty,
  meetingTaskForNote,
  proposeMeetingSpec,
  type SetAsideWhy,
} from "../../../lib/code/meeting-task";
import { messageFromError } from "../../../lib/errors";
import { t } from "../../../lib/i18n";
import { validateAgentWorkingDir } from "../../../lib/tauri";

type ItemBlock = "decisions" | "constraints" | "acceptance" | "questions";

const BLOCKS: ItemBlock[] = ["decisions", "constraints", "acceptance", "questions"];

function blockLabel(block: MeetingBlock): string {
  switch (block) {
    case "title":
      return t("Title");
    case "decisions":
      return t("Decisions");
    case "constraints":
      return t("Constraints");
    case "acceptance":
      return t("Acceptance criteria");
    case "questions":
      return t("Open questions");
    case "files":
      return t("Files");
  }
}

function whyLabel(why: SetAsideWhy): string {
  switch (why) {
    case "claims_permission":
      return t(
        "It approves or allows something. A meeting cannot: you answer each question in Code mode.",
      );
    case "copies_the_meeting":
      return t("It copies the meeting word for word. Rewrite it in your own words to keep it.");
    case "holds_a_secret":
      return t("It holds what looks like a key or a password, which a spec never keeps.");
    case "too_long":
      return t("It is too long for one line.");
    case "too_many":
      return t("This part already has as many lines as it can hold.");
    case "not_in_the_folder":
      return t("This file is not in the folder.");
  }
}

/**
 * From a meeting note to a code task (lot C8.4, ADR-0146), desktop only.
 *
 * The person picks the folder, asks for a spec (one model call that reads the
 * transcript), reads and edits it, and starts a chat in Code mode on that
 * folder, in Plan: nothing runs before their click, and what the meeting said
 * grants nothing to the agent. The pull request opened from that chat cites
 * the task by a reference of its own.
 *
 * Rust says whether a run from a meeting can run here in a runtime of its
 * own (`ownRuntime`): until it answers, and when it says no, nothing here
 * proposes (a paid call) or starts.
 */
export function MeetingTaskPanel({ noteId }: { noteId: string }) {
  const [ownRuntime, setOwnRuntime] = useState<boolean | null>(null);
  const [task, setTask] = useState<MeetingTask | null>(null);
  const [spec, setSpec] = useState<MeetingSpec | null>(null);
  const [setAside, setSetAside] = useState<MeetingSetAside[]>([]);
  const [folder, setFolder] = useState<string | null>(() => recentWorkingDirs()[0] ?? null);
  const [busy, setBusy] = useState<"propose" | "start" | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [open, setOpen] = useState(false);
  // Held synchronously: two clicks in one React batch see no render between
  // them, so `busy` alone would let both through (third pass, b7).
  const acting = useRef(false);

  useEffect(() => {
    let live = true;
    setOwnRuntime(null);
    setTask(null);
    setSpec(null);
    setSetAside([]);
    setError(null);
    meetingTaskForNote(noteId)
      .then(({ task: found, ownRuntime: own }) => {
        if (!live) return;
        setOwnRuntime(own);
        if (!found) return;
        setTask(found);
        setSpec(found.proposal?.spec ?? null);
        setSetAside(found.proposal?.setAside ?? []);
        setFolder(found.folder);
      })
      .catch((err) => {
        if (live) setError(messageFromError(err));
      });
    return () => {
      live = false;
    };
  }, [noteId]);

  const chooseFolder = useCallback(async () => {
    try {
      const selected = await openFileDialog({
        directory: true,
        multiple: false,
        title: t("Choose the repository for this task"),
      });
      if (!selected || Array.isArray(selected)) return;
      const validation = await validateAgentWorkingDir(selected);
      setFolder(validation.path);
    } catch (err) {
      setError(messageFromError(err));
    }
  }, []);

  const propose = useCallback(async () => {
    if (!folder || acting.current) return;
    acting.current = true;
    setBusy("propose");
    setError(null);
    try {
      const proposed = await proposeMeetingSpec(noteId, folder);
      setOwnRuntime(proposed.ownRuntime);
      setTask(proposed);
      setSpec(proposed.proposal?.spec ?? null);
      setSetAside(proposed.proposal?.setAside ?? []);
    } catch (err) {
      setError(messageFromError(err));
    } finally {
      acting.current = false;
      setBusy(null);
    }
  }, [folder, noteId]);

  const start = useCallback(async () => {
    if (!task || !spec || acting.current) return;
    acting.current = true;
    setBusy("start");
    setError(null);
    try {
      const accepted = await acceptMeetingSpec(task.id, spec);
      setSpec(accepted.spec);
      if (accepted.setAside.length) {
        // An edit was set aside: the person reads the spec as it now is
        // before anything starts.
        setSetAside(accepted.setAside);
        setError(t("Some lines were set aside. Read the spec again, then start."));
        return;
      }
      handOffMeetingTask({ ...accepted, title: accepted.spec.title });
      window.dispatchEvent(new CustomEvent(AGENT_OPEN_EVENT, { detail: {} }));
    } catch (err) {
      setError(messageFromError(err));
    } finally {
      acting.current = false;
      setBusy(null);
    }
  }, [spec, task]);

  const editItem = (block: ItemBlock, index: number, text: string) => {
    setSpec((current) =>
      current
        ? {
            ...current,
            [block]: current[block].map((item, i) => (i === index ? { ...item, text } : item)),
          }
        : current,
    );
  };

  const removeItem = (block: ItemBlock, index: number) => {
    setSpec((current) =>
      current ? { ...current, [block]: current[block].filter((_, i) => i !== index) } : current,
    );
  };

  const addItem = (block: ItemBlock) => {
    setSpec((current) =>
      current ? { ...current, [block]: [...current[block], { text: "", turns: [] }] } : current,
    );
  };

  const removeFile = (file: string) => {
    setSpec((current) =>
      current ? { ...current, files: current.files.filter((name) => name !== file) } : current,
    );
  };

  if (!open && !task) {
    return (
      <section className="meeting-task" aria-label={t("Code task from this meeting")}>
        <button type="button" className="primary-action" onClick={() => setOpen(true)}>
          <IconCode size={13} />
          {t("Turn into a code task")}
        </button>
      </section>
    );
  }

  const launched = task?.status === "launched";
  // Rust says; until it has, nothing proposes or starts.
  const canRun = ownRuntime === true;

  return (
    <section className="meeting-task" aria-label={t("Code task from this meeting")}>
      <h3 className="meeting-task-heading">{t("Code task from this meeting")}</h3>
      {error ? (
        <p className="meeting-task-error" role="alert">
          {error}
        </p>
      ) : null}

      <div className="meeting-task-folder">
        <span className="meeting-task-folder-name">
          {folder ? workingDirDisplayName(folder) : t("No folder chosen")}
        </span>
        <button
          type="button"
          className="primary-action"
          disabled={busy !== null}
          onClick={() => void chooseFolder()}
        >
          {t("Choose a folder")}
        </button>
      </div>
      {ownRuntime === false ? (
        <p className="meeting-task-unsandboxed">
          {t(
            "On this computer, chats in Code mode share the runtime that can read your notes. A run from a meeting reads only its spec, so it cannot start here.",
          )}
        </p>
      ) : null}

      {!task || task.folder !== folder ? (
        canRun ? (
          <div className="meeting-task-invite">
            <p className="meeting-task-note">
              {t(
                "One model call in Carpe Diem's secure enclave reads the transcript and proposes a spec: decisions, constraints and acceptance criteria. Nothing starts until you read it and click.",
              )}
            </p>
            <button
              type="button"
              className="primary-action"
              disabled={!folder || busy !== null}
              onClick={() => void propose()}
            >
              {busy === "propose" ? t("Proposing...") : t("Propose a spec")}
            </button>
          </div>
        ) : null
      ) : !spec ? (
        <div className="meeting-task-invite">
          <p className="meeting-task-note">
            {launched
              ? t(
                  "This spec started a chat in Code mode. Its pull request cites this task by a reference of its own, never the meeting's words.",
                )
              : t("This spec is no longer kept on this device. Propose it again to read it.")}
          </p>
          {canRun ? (
            <button
              type="button"
              className="primary-action"
              disabled={busy !== null}
              onClick={() => void propose()}
            >
              {launched ? t("Propose a new spec") : t("Propose again")}
            </button>
          ) : null}
        </div>
      ) : (
        <>
          <label className="meeting-task-title">
            <span>{blockLabel("title")}</span>
            <input
              value={spec.title}
              disabled={launched}
              onChange={(event) => setSpec({ ...spec, title: event.target.value })}
            />
          </label>
          {BLOCKS.map((block) => (
            <div key={block} className="meeting-task-block">
              <h4>{blockLabel(block)}</h4>
              {spec[block].map((item, index) => (
                // biome-ignore lint/suspicious/noArrayIndexKey: a line has no identity but its place in the block, and its text changes as it is typed
                <div key={`${block}-${index}`} className="meeting-task-item">
                  <textarea
                    value={item.text}
                    disabled={launched}
                    rows={2}
                    aria-label={blockLabel(block)}
                    onChange={(event) => editItem(block, index, event.target.value)}
                  />
                  {!launched ? (
                    <button
                      type="button"
                      className="icon-button"
                      aria-label={t("Remove this line")}
                      onClick={() => removeItem(block, index)}
                    >
                      <IconTrashCan size={13} />
                    </button>
                  ) : null}
                </div>
              ))}
              {!launched ? (
                <button type="button" className="meeting-task-add" onClick={() => addItem(block)}>
                  {t("Add a line")}
                </button>
              ) : null}
            </div>
          ))}
          {spec.files.length ? (
            <div className="meeting-task-block">
              <h4>{blockLabel("files")}</h4>
              <ul className="meeting-task-files">
                {spec.files.map((file) => (
                  <li key={file}>
                    <code>{file}</code>
                    {!launched ? (
                      <button
                        type="button"
                        className="icon-button"
                        aria-label={t("Remove this file")}
                        onClick={() => removeFile(file)}
                      >
                        <IconTrashCan size={13} />
                      </button>
                    ) : null}
                  </li>
                ))}
              </ul>
            </div>
          ) : null}
          {setAside.length ? (
            <div className="meeting-task-block meeting-task-set-aside">
              <h4>{t("Set aside")}</h4>
              <ul>
                {setAside.map((aside) => (
                  <li key={`${aside.block}-${aside.text}`}>
                    <span className="meeting-task-set-aside-text">{aside.text}</span>
                    <span className="meeting-task-note">{whyLabel(aside.why)}</span>
                  </li>
                ))}
              </ul>
            </div>
          ) : null}
          {launched ? (
            <p className="meeting-task-note">
              {t(
                "This spec started a chat in Code mode. Its pull request cites this task by a reference of its own, never the meeting's words.",
              )}
            </p>
          ) : canRun ? (
            <>
              <p className="meeting-task-note">
                {t(
                  "The agent reads this spec as text from a meeting: no sentence in it allows anything. To allow an action, answer its question in Code mode or keep a rule there.",
                )}
              </p>
              <p className="meeting-task-note">
                {t(
                  "The spec goes to the agent as you read it here. Sub Rosa masks what looks like a key or a token, but not a password said in words: read it before you start.",
                )}
              </p>
              <div className="meeting-task-actions">
                <button
                  type="button"
                  className="primary-action"
                  disabled={busy !== null || meetingSpecIsEmpty(spec)}
                  onClick={() => void start()}
                >
                  {busy === "start" ? t("Starting...") : t("Plan it in Code mode")}
                </button>
                <button
                  type="button"
                  className="primary-action"
                  disabled={busy !== null}
                  onClick={() => void propose()}
                >
                  {t("Propose again")}
                </button>
              </div>
            </>
          ) : null}
          {launched && canRun ? (
            <button
              type="button"
              className="primary-action"
              disabled={busy !== null}
              onClick={() => void propose()}
            >
              {t("Propose a new spec")}
            </button>
          ) : null}
        </>
      )}
    </section>
  );
}
