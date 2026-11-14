import "../../styles/code-trust.css";
import { IconShield } from "central-icons/IconShield";
import { IconShieldCheck } from "central-icons/IconShieldCheck";
import { useEffect, useRef, useState } from "react";
import {
  DETAILS_SHOWN,
  decideProjectTrust,
  entryNote,
  detailSentence,
  isBroadRule,
  itemEffect,
  itemTitle,
  needsAnswer,
  type ProjectTrustItem,
  type ProjectTrustStatus,
  setTrustTarget,
  useProjectTrust,
  useTrustTarget,
  visible,
} from "../../lib/code/project-trust";
import { clearProjectFiles, loadProjectFiles } from "../../lib/code/project-commands";
import { messageFromError } from "../../lib/errors";
import { t } from "../../lib/i18n";
import { Dialog } from "../ui/Dialog";
import { ProjectCommandDialogs } from "./ProjectCommandForm";

/**
 * Project trust in the chat's session bar while Code mode is on (lot C3.2):
 * the folder's standing, and the card that lists what the folder brings and
 * asks the person to trust it or keep it read only. The card opens by itself
 * when the folder was never answered, or changed since. The run bar of lots
 * C2.x will hold it; until then it sits beside Code mode's buttons.
 */
export function ProjectTrust({ folder, sessionId }: { folder: string; sessionId: string }) {
  const { status, setStatus } = useProjectTrust(folder, true);
  // This chat's Code mode folder is what an approval card may offer to
  // trust, and nothing else.
  useEffect(() => {
    setTrustTarget({ sessionId, folder });
    return () => setTrustTarget(null);
  }, [sessionId, folder]);
  // What a trusted folder brings to the composer (lot C3.3): its commands
  // in the slash menu, its references in the mentions. Read again whenever
  // the folder's standing or content changes; nothing while not trusted.
  const trustedAt = status?.state === "trusted" ? status.inventory.fingerprint : null;
  useEffect(() => {
    void loadProjectFiles(folder, sessionId, trustedAt !== null);
  }, [folder, sessionId, trustedAt]);
  useEffect(() => clearProjectFiles, []);
  const [open, setOpen] = useState(false);
  const asked = useRef<string | null>(null);
  const fingerprint = status?.inventory.fingerprint ?? null;
  const pending = status ? needsAnswer(status.state) : false;

  // Asked once for each content: closing the card does not reopen it.
  useEffect(() => {
    if (pending && fingerprint && asked.current !== fingerprint) {
      asked.current = fingerprint;
      setOpen(true);
    }
  }, [pending, fingerprint]);

  if (!status) return null;
  const trusted = status.state === "trusted";
  const Icon = trusted ? IconShieldCheck : IconShield;
  return (
    <>
      <ProjectCommandDialogs />
      <button
        type="button"
        className="code-mode-toggle code-trust-chip"
        data-attention={pending ? "true" : undefined}
        title={chipTitle(status)}
        onClick={() => setOpen(true)}
      >
        <Icon size={13} aria-hidden />
        {chipLabel(status)}
      </button>
      {open ? (
        <TrustCard
          status={status}
          sessionId={sessionId}
          onClose={() => setOpen(false)}
          onDecided={(next) => {
            setStatus(next);
            setOpen(false);
          }}
        />
      ) : null}
    </>
  );
}

/**
 * "Trust this folder" on an approval card asked because the folder is not
 * trusted yet (lot C3.2, fifth pass): it opens the same trust card, which
 * lists what the folder brings, and only the person's choice there trusts
 * it. The folder is the chat's own Code mode folder as the app recorded it
 * (the session bar's), never a path the card carries (the runtime relays
 * the card); Rust checks it again against that chat. The card's own answer
 * (once, always, deny) stays the person's next step.
 */
export function TrustFromApproval() {
  const chosen = useTrustTarget();
  const folder = chosen?.folder ?? "";
  const { status, setStatus } = useProjectTrust(folder, folder !== "");
  const [open, setOpen] = useState(false);
  if (!status || status.state === "trusted" || status.state === "incomplete") return null;
  return (
    <>
      <button
        type="button"
        className="btn btn-secondary code-trust-from-approval"
        onClick={() => setOpen(true)}
      >
        <IconShield size={13} aria-hidden />
        {t("Trust this folder")}
      </button>
      {open ? (
        <TrustCard
          status={status}
          sessionId={chosen?.sessionId ?? ""}
          onClose={() => setOpen(false)}
          onDecided={(next) => {
            setStatus(next);
            setOpen(false);
          }}
        />
      ) : null}
    </>
  );
}

function chipLabel(status: ProjectTrustStatus): string {
  switch (status.state) {
    case "trusted":
      return t("Trusted folder");
    case "changed":
      return t("Folder changed");
    case "unknown":
      return t("Trust this folder?");
    default:
      return t("Read only");
  }
}

function chipTitle(status: ProjectTrustStatus): string {
  switch (status.state) {
    case "trusted":
      return t("You trust what this folder brings. See what it is.");
    case "changed":
      return t("What this folder brings changed since you answered. Look at it again.");
    case "incomplete":
      return t("This folder brings more than Sub Rosa can check, so it stays read only.");
    case "unknown":
      return t("This folder brings files that can run programs or instruct the assistant.");
    default:
      return t("You kept this folder read only. See what it brings.");
  }
}

function TrustCard({
  status,
  sessionId,
  onClose,
  onDecided,
}: {
  status: ProjectTrustStatus;
  sessionId: string;
  onClose: () => void;
  onDecided: (next: ProjectTrustStatus) => void;
}) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const incomplete = status.state === "incomplete";
  const decide = (choice: "trusted" | "read_only") => {
    setBusy(true);
    setError(null);
    void decideProjectTrust(status.folder, status.inventory.fingerprint, choice, sessionId)
      .then(onDecided)
      .catch((cause) => setError(messageFromError(cause)))
      .finally(() => setBusy(false));
  };
  return (
    <Dialog
      open
      onClose={onClose}
      className="code-trust-dialog"
      leading={<IconShield size={16} aria-hidden />}
      title={t("Trust this folder?")}
      description={
        status.state === "changed"
          ? t(
              "What this folder brings changed since you answered, so Sub Rosa asks again. Until you trust it, none of it runs or counts.",
            )
          : status.inventory.items.length === 0
            ? t(
                "This folder brings no file that instructs the assistant. Until you trust it, its builds, tests and scripts ask before they run. The assistant can always read the code.",
              )
            : t(
                "This folder brings files that can run programs or instruct the assistant. Until you trust it, none of it runs or counts, and its builds, tests and scripts ask before they run. The assistant can always read the code.",
              )
      }
      footer={
        <>
          <button
            type="button"
            className="btn btn-secondary"
            disabled={busy}
            onClick={() => decide("read_only")}
          >
            {t("Read only")}
          </button>
          <button
            type="button"
            className="btn btn-primary"
            disabled={busy || incomplete}
            onClick={() => decide("trusted")}
          >
            {t("Trust this folder")}
          </button>
        </>
      }
    >
      <div className="code-trust-body">
        {/* The whole path: the person sees which folder they trust. */}
        <p className="code-trust-folder">
          <code>{visible(status.folder)}</code>
        </p>
        {incomplete ? (
          <p className="code-trust-note" role="note">
            {t("This folder brings more than Sub Rosa can check, so it can only stay read only.")}
          </p>
        ) : null}
        {error ? (
          <p className="code-trust-error" role="alert">
            {error}
          </p>
        ) : null}
        <p className="code-trust-note">
          {t(
            "Until you trust it, git does not work in it, its builds, tests and scripts ask before they run, and the terminal's PATH stays fixed: your shell's start-up files are read outside the folder, its hooks do not run, and nvm use, a virtual environment's activate or export PATH fail. Trusting it lets them run in the sandbox without asking, and git run the repository's hooks.",
          )}
        </p>
        <ul className="code-trust-list">
          {status.inventory.items.map((item) => (
            <TrustItem key={`${item.kind}:${item.path}`} item={item} />
          ))}
        </ul>
        <p className="code-trust-note">
          {t(
            "Your answer is kept by Sub Rosa, never in the folder, and asked again when these files change.",
          )}
        </p>
      </div>
    </Dialog>
  );
}

function Detail({ detail }: { detail: string }) {
  const sentence = detailSentence(detail);
  if (sentence !== null) {
    return <span className="code-trust-item-effect">{visible(sentence)}</span>;
  }
  const broad = isBroadRule(detail);
  return (
    <code data-broad={broad ? "true" : undefined}>
      {broad ? `${t("Allows everything:")} ` : null}
      {visible(detail)}
    </code>
  );
}

function TrustItem({ item }: { item: ProjectTrustItem }) {
  const note = entryNote(item.entry);
  // Every detail is shown: past a few, the rest unfolds, never cut.
  const shown = item.details.slice(0, DETAILS_SHOWN);
  const rest = item.details.slice(DETAILS_SHOWN);
  return (
    <li className="code-trust-item" data-broad={item.broad ? "true" : undefined}>
      <span className="code-trust-item-head">
        <span className="code-trust-item-title">{itemTitle(item.kind)}</span>
        <code className="code-trust-item-path">{visible(item.path)}</code>
      </span>
      <span className="code-trust-item-effect">{itemEffect(item.kind)}</span>
      {item.broad ? (
        <span className="code-trust-item-warning" role="note">
          {t("One of these rules allows everything: read it before you trust the folder.")}
        </span>
      ) : null}
      {note ? <span className="code-trust-item-effect">{note}</span> : null}
      {shown.length ? (
        <span className="code-trust-item-details">
          {shown.map((detail) => (
            <Detail key={detail} detail={detail} />
          ))}
        </span>
      ) : null}
      {rest.length ? (
        <details className="code-trust-item-more">
          <summary>{t("{count} more", { count: rest.length })}</summary>
          <span className="code-trust-item-details">
            {rest.map((detail) => (
              <Detail key={detail} detail={detail} />
            ))}
          </span>
        </details>
      ) : null}
    </li>
  );
}
