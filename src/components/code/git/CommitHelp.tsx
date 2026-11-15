import { t } from "../../../lib/i18n";

/** Where the copied message goes: the system clipboard, a fake in tests. */
export type ClipboardWriter = { writeText: (text: string) => Promise<void> };

/**
 * How to commit with the repository's hooks (ADR-0126, addendum
 * 2026-11-15): the app never runs them, the person commits from their
 * terminal. No shell command is ever built with data in it (the message
 * comes from a model): the button copies the message alone, as plain
 * text, and the commands shown are fixed.
 */
export function CommitHelp({
  message,
  clipboard,
  onCopied,
  onError,
}: {
  message: string;
  clipboard: ClipboardWriter;
  onCopied: () => void;
  onError: (cause: unknown) => void;
}) {
  return (
    <div className="code-git-actions">
      <p className="code-git-muted">
        {t(
          "Sub Rosa commits without the repository's hooks. To run them, commit from your terminal.",
        )}{" "}
        {t("Paste this message with {editor}, which opens your editor, or with {stdin}.", {
          editor: "git commit",
          stdin: "git commit -F -",
        })}
      </p>
      <button
        type="button"
        className="btn btn-ghost"
        disabled={message.trim() === ""}
        onClick={() => void clipboard.writeText(message).then(onCopied).catch(onError)}
      >
        {t("Copy the message")}
      </button>
    </div>
  );
}
