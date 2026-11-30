import { listen } from "@tauri-apps/api/event";
import { IconShieldCheck } from "central-icons/IconShieldCheck";
import { IconShieldCrossed } from "central-icons/IconShieldCrossed";
import { useCallback, useEffect, useState } from "react";
import {
  codeRunProvenance,
  type CommitNote,
  PROVENANCE_EVENT,
  type RunProvenance as Provenance,
} from "../../lib/code/provenance";
import { t } from "../../lib/i18n";
import { ShareRun } from "./ShareRun";

/**
 * The run's provenance in the run bar (lot C8.2, ADR-0131): verified or
 * not, and that the completions' receipts are absent. Read when the bar
 * mounts, on a click, and when Rust says a commit's note was written or
 * refused (the note is written beside the commit, never in its way),
 * never on a timer.
 */
export function RunProvenance({ sessionId }: { sessionId: string }) {
  const [provenance, setProvenance] = useState<Provenance | null>(null);
  const load = useCallback(() => {
    codeRunProvenance(sessionId)
      .then(setProvenance)
      .catch(() => setProvenance(null));
  }, [sessionId]);
  useEffect(() => {
    load();
    let unlisten: (() => void) | undefined;
    let stopped = false;
    void listen<{ sessionId: string }>(PROVENANCE_EVENT, (event) => {
      if (event.payload.sessionId === sessionId) load();
    })
      .then((stop) => {
        if (stopped) stop();
        else unlisten = stop;
      })
      .catch(() => {
        // No event bridge (a browser preview): read on a click alone.
      });
    return () => {
      stopped = true;
      unlisten?.();
    };
  }, [load, sessionId]);

  if (!provenance || provenance.state === "none") return null;
  return (
    <>
      <ProvenanceButton provenance={provenance} onClick={load} />
      {/* Lot C8.8: the run as one encrypted file the recipient replays. */}
      {provenance.runId ? <ShareRun runId={provenance.runId} /> : null}
    </>
  );
}

function ProvenanceButton({
  provenance,
  onClick,
}: {
  provenance: Provenance;
  onClick: () => void;
}) {
  const verified = provenance.state === "verified";
  const outside = provenance.state === "verified_outside_jail";
  const partial = provenance.partial?.includes("app_run") ?? false;
  return (
    <button
      type="button"
      className="code-mode-toggle"
      data-provenance={provenance.state}
      title={titleOf(provenance)}
      onClick={onClick}
    >
      {verified ? (
        <IconShieldCheck size={13} aria-hidden />
      ) : (
        <IconShieldCrossed size={13} aria-hidden />
      )}
      {verified
        ? t("Provenance: verified")
        : outside
          ? t("Provenance: verified outside the jail")
          : t("Provenance: not verified")}
      {partial ? <span>{t("· partial journal")}</span> : null}
      {provenance.note?.state === "writing" ? (
        <span>{t("· writing the commit's note")}</span>
      ) : null}
      {provenance.note?.state === "refused" ? <span>{t("· commit without a note")}</span> : null}
      {provenance.receiptsAbsent && provenance.completions > 0 ? (
        <span>{t("· receipts absent")}</span>
      ) : null}
    </button>
  );
}

function titleOf(provenance: Provenance): string {
  const note = noteOf(provenance.note, provenance.runId);
  return note ? `${note} ${verdictOf(provenance)}` : verdictOf(provenance);
}

/** Why the chat's last commit has no note yet, or none at all. */
function noteOf(note: CommitNote | null | undefined, runId: string | null | undefined): string {
  if (!note) return "";
  if (note.state === "writing") {
    return t("The note of commit {commit} is being written.", { commit: note.commit });
  }
  if (note.code === "code_provenance_followed") {
    return t(
      "Commit {commit} has no provenance note: a run of the code CLI still follows this run and may write its lines. Once it ends, attach the note with subrosa-code provenance attach {run} {commit}.",
      { commit: note.commit, run: runId ?? t("unknown") },
    );
  }
  if (note.code === "code_provenance_no_locks") {
    return t("Commit {commit} has no provenance note: this data folder does not take file locks.", {
      commit: note.commit,
    });
  }
  return t("Commit {commit} has no provenance note: it could not be written.", {
    commit: note.commit,
  });
}

function verdictOf(provenance: Provenance): string {
  const receipts = t(
    "Carpe Diem's TEE attests the inference, not what ran on this device, and it returns no receipt per completion: this device's signature covers the rest.",
  );
  const run = runOf(provenance);
  const partial = provenance.partial?.includes("app_run")
    ? ` ${t("Partial journal: the app's runs do not record their tool calls and completions yet.")}`
    : "";
  if (provenance.state === "verified") {
    return `${t("This run's journal is chained and signed by this device's key.")}${run}${partial} ${receipts}`;
  }
  if (provenance.state === "verified_outside_jail") {
    return `${t("This run's journal is chained and signed, but nothing in it says the run worked in the jail: the agent could reach this device's keys and database, so this device's own trust does not hold for it.")}${run}${partial} ${receipts}`;
  }
  return `${reasonOf(provenance.code)} ${receipts}`;
}

/** The run's model, mode and engine, as its journal records them (escaped
 * by Rust before they reach the page). */
function runOf(provenance: Provenance): string {
  const models = provenance.models?.length ? provenance.models.join(", ") : t("unknown");
  return ` ${t("Model: {models}. Mode: {mode}. Engine: {engine}.", {
    models,
    mode: provenance.mode ?? t("unknown"),
    engine: provenance.engine ?? t("unknown"),
  })}`;
}

function reasonOf(code: string | null | undefined): string {
  switch (code) {
    case "unsigned":
      return t("Not signed yet: the journal is signed when the run ends and at each commit.");
    case "untrusted_key":
      return t("Signed by a key this device does not list.");
    case "diff_not_compared":
      return t("The commit's diff could not be compared with the journal.");
    case "undeclared_change":
      return t("The commit holds a change the journal does not declare.");
    case "incomplete":
      return t(
        "Some lines of this journal are not accounted for (lost, or followed by a process that stopped without settling): it is incomplete.",
      );
    case "no_locks":
      return t(
        "This data folder does not take file locks (a network or synced volume, for one), so a process that follows a run cannot be told from one that died: nothing was followed or sealed. Use a data folder on this computer's own disk.",
      );
    case "opened":
      return t("The commit's note does not open the journal's record of a file it changes.");
    default:
      return t("The journal was changed or cannot be read.");
  }
}
