import { writeText } from "@tauri-apps/plugin-clipboard-manager";
import { IconCheckmark1Small } from "central-icons/IconCheckmark1Small";
import { IconClipboard } from "central-icons/IconClipboard";
import { useEffect, useRef, useState } from "react";
import { t } from "../../lib/i18n";

/** Puts `text` on the clipboard: the app's own clipboard first, the
 * browser's where there is no app (the web client, a bench). */
export async function copyToClipboard(text: string): Promise<boolean> {
  try {
    await writeText(text);
    return true;
  } catch {
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch {
      return false;
    }
  }
}

/** "Copy", then "Copied" for a moment. Copying is a convenience: a refused
 * clipboard leaves the button as it was rather than raising an error. */
export function ChatCopyButton({ text, label }: { text: string; label: string }) {
  const [copied, setCopied] = useState(false);
  const timer = useRef<number | undefined>(undefined);
  useEffect(() => () => window.clearTimeout(timer.current), []);
  const copy = async () => {
    if (!(await copyToClipboard(text))) return;
    setCopied(true);
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => setCopied(false), 1600);
  };
  return (
    <button
      type="button"
      className="chat-md-action"
      onClick={() => void copy()}
      aria-label={label}
      data-copied={copied || undefined}
    >
      {copied ? (
        <IconCheckmark1Small size={14} aria-hidden="true" />
      ) : (
        <IconClipboard size={14} aria-hidden="true" />
      )}
      <span>{copied ? t("Copied") : t("Copy")}</span>
    </button>
  );
}
