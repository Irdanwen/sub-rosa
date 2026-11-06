import "../../styles/code-trust.css";
import { IconShield } from "central-icons/IconShield";
import { IconShieldCheck } from "central-icons/IconShieldCheck";
import { useEffect, useRef, useState } from "react";
import {
  decideProjectTrust,
  entryNote,
  itemEffect,
  itemTitle,
  needsAnswer,
  type ProjectTrustItem,
  type ProjectTrustStatus,
  useProjectTrust,
} from "../../lib/code/project-trust";
import { messageFromError } from "../../lib/errors";
import { t } from "../../lib/i18n";
import { Dialog } from "../ui/Dialog";

/**
 * Project trust in the chat's session bar while Code mode is on (lot C3.2):
 * the folder's standing, and the card that lists what the folder brings and
 * asks the person to trust it or keep it read only. The card opens by itself
 * when the folder was never answered, or changed since. The run bar of lots
 * C2.x will hold it; until then it sits beside Code mode's buttons.
 */
export function ProjectTrust({ folder }: { folder: string }) {
  const { status, setStatus } = useProjectTrust(folder, true);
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

  if (!status || status.state === "empty") return null;
  const trusted = status.state === "trusted";
  const Icon = trusted ? IconShieldCheck : IconShield;
  return (
    <>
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
  onClose,
  onDecided,
}: {
  status: ProjectTrustStatus;
  onClose: () => void;
  onDecided: (next: ProjectTrustStatus) => void;
}) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const incomplete = status.state === "incomplete";
  const decide = (choice: "trusted" | "read_only") => {
    setBusy(true);
    setError(null);
    void decideProjectTrust(status.folder, status.inventory.fingerprint, choice)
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
          : t(
              "This folder brings files that can run programs or instruct the assistant. Until you trust it, none of it runs or counts. The assistant can always read the code.",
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

function TrustItem({ item }: { item: ProjectTrustItem }) {
  const note = entryNote(item.entry);
  return (
    <li className="code-trust-item">
      <span className="code-trust-item-head">
        <span className="code-trust-item-title">{itemTitle(item.kind)}</span>
        <code className="code-trust-item-path">{item.path}</code>
      </span>
      <span className="code-trust-item-effect">{itemEffect(item.kind)}</span>
      {note ? <span className="code-trust-item-effect">{note}</span> : null}
      {item.details.length ? (
        <span className="code-trust-item-details">
          {item.details.map((detail) => (
            <code key={detail}>{detail}</code>
          ))}
        </span>
      ) : null}
    </li>
  );
}
