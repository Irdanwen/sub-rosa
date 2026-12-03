import "../../../styles/code-hunks.css";
import { IconArrowUndoUp } from "central-icons/IconArrowUndoUp";
import { IconBubbleText } from "central-icons/IconBubbleText";
import { IconCheckmark1Small } from "central-icons/IconCheckmark1Small";
import { type RefObject, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { actOnHunk, askForFix } from "../../../lib/code/hunk-review";
import { learnFromFixRequest } from "../../../lib/code/learned-rules";
import {
  commentOn,
  type HunkComment,
  type HunkRisk,
  type ReviewedHunk,
  reviewHunks,
  step,
  visibleHunks,
} from "../../../lib/code/hunks";
import type { FileChange } from "../../../lib/code-mode";
import { messageFromError } from "../../../lib/errors";
import { t } from "../../../lib/i18n";
import { HunkDiff } from "./HunkDiff";

/*
 * The review by hunk (lot C2.2), inside Code mode's change review: each
 * text file's diff cut into hunks, each kept, reverted or commented on its
 * own, entirely from the keyboard (J and K to move, A to keep, R to revert,
 * twice, C to comment), with "Hide shape changes" and a risk for each hunk.
 * Rust keeps and reverts (`code_review_hunk`); the comments go to the agent
 * together with "Ask for a fix".
 */

export function hunkKey(hunk: Pick<ReviewedHunk, "path" | "index">): string {
  return `${hunk.path}#${hunk.index}`;
}

/** Whether a change is reviewed hunk by hunk: a text file with a diff. */
export function reviewableByHunk(change: FileChange): boolean {
  return Boolean(change.diff) && !change.binary && !change.sensitive && change.revertible;
}

function riskLabel(risk: HunkRisk): string {
  switch (risk) {
    case "shape":
      return t("Shape only");
    case "low":
      return t("Low risk");
    case "medium":
      return t("Medium risk");
    default:
      return t("High risk");
  }
}

function riskTitle(hunk: ReviewedHunk): string {
  if (hunk.runs) {
    return t(
      "This file runs on your side, outside the sandbox: your shell runs it when you enter the folder, or git when you commit.",
    );
  }
  if (hunk.risk === "shape") {
    return t("Only spaces and line breaks moved: the code reads the same.");
  }
  return hunk.codeTokens === 1
    ? t("1 token of code changed")
    : t("{count} tokens of code changed", { count: hunk.codeTokens });
}

/** True when a key press belongs to a field, not to the review. */
function typing(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  if (target instanceof HTMLInputElement) {
    return !["checkbox", "radio", "button", "submit", "reset"].includes(target.type);
  }
  return target.isContentEditable || target.tagName === "TEXTAREA" || target.tagName === "SELECT";
}

export function useHunkReview({
  sessionId,
  changes,
  open,
  setOpen,
  reload,
  setError,
  scope,
}: {
  /** Where the review's keys act: the focus must be inside (the panel is
   * not modal, so a J typed elsewhere is not the review's). */
  scope?: RefObject<HTMLElement>;
  sessionId: string;
  changes: FileChange[];
  open: Set<string>;
  setOpen: (update: (current: Set<string>) => Set<string>) => void;
  reload: () => void;
  setError: (message: string | null) => void;
}) {
  const [hideShape, setHideShape] = useState(false);
  // The review serves as staging (lot C5.1): what is kept is staged too.
  const [stageKept, setStageKept] = useState(false);
  const staging = useRef(stageKept);
  staging.current = stageKept;
  const [focused, setFocused] = useState<string | null>(null);
  const [confirming, setConfirming] = useState<string | null>(null);
  const [commenting, setCommenting] = useState<string | null>(null);
  const [comments, setComments] = useState<Map<string, HunkComment>>(new Map());
  const [busy, setBusy] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  /** Where the focus was in the list, so it stays there when the hunk goes. */
  const position = useRef(-1);
  // What a key press reads: set at once by a gesture, so a second key that
  // comes before the next render (J then C, R then R) sees the first.
  const live = useRef({ focused, confirming, busy });
  useEffect(() => {
    live.current = { focused, confirming, busy };
  }, [focused, confirming, busy]);

  const byPath = useMemo(() => {
    const map = new Map<string, ReviewedHunk[]>();
    for (const change of changes) {
      map.set(
        change.path,
        reviewableByHunk(change)
          ? reviewHunks(
              change.path,
              change.diff,
              change.truncated,
              change.runs === true,
              change.multilineStrings,
            )
          : [],
      );
    }
    return map;
  }, [changes]);

  const flat = useMemo(
    () => changes.flatMap((change) => visibleHunks(byPath.get(change.path) ?? [], hideShape)),
    [changes, byPath, hideShape],
  );

  // After a reload the focus stays at its place in the list.
  useEffect(() => {
    if (focused && flat.some((hunk) => hunkKey(hunk) === focused)) return;
    if (position.current < 0 || flat.length === 0) {
      setFocused(null);
      return;
    }
    const next = flat[Math.min(position.current, flat.length - 1)];
    const key = next ? hunkKey(next) : null;
    setFocused(key);
    // The part acted on is gone with the focus it held: the next one takes
    // it, so the review's keys go on acting in the panel.
    requestAnimationFrame(() => {
      const active = document.activeElement;
      const lost = !active || active === document.body;
      if (!key || !(lost || scope?.current?.contains(active))) return;
      if (typing(active)) return;
      const element = document.querySelector<HTMLElement>(`[data-hunk="${CSS.escape(key)}"]`);
      (element ?? scope?.current)?.focus({ preventScroll: true });
    });
  }, [flat, focused, scope]);

  const focus = useCallback(
    (index: number) => {
      const hunk = flat[index];
      if (!hunk) return;
      position.current = index;
      const key = hunkKey(hunk);
      live.current = { ...live.current, focused: key, confirming: null };
      setFocused(key);
      setConfirming(null);
      setOpen((current) => (current.has(hunk.path) ? current : new Set(current).add(hunk.path)));
      requestAnimationFrame(() => {
        const element = document.querySelector<HTMLElement>(`[data-hunk="${CSS.escape(key)}"]`);
        // A comment opened meanwhile (C right after J) keeps the keyboard.
        if (!typing(document.activeElement) && live.current.focused === key) {
          element?.focus({ preventScroll: true });
        }
        element?.scrollIntoView?.({ block: "nearest" });
      });
    },
    [flat, setOpen],
  );

  const act = useCallback(
    (hunk: ReviewedHunk, action: "keep" | "revert") => {
      // One action at a time, by key or by mouse (audit P2): a second
      // click lands on a list the first is about to change.
      if (live.current.busy) return;
      const key = hunkKey(hunk);
      if (action === "revert" && live.current.confirming !== key) {
        live.current = { ...live.current, confirming: key };
        setConfirming(key);
        return;
      }
      live.current = { ...live.current, confirming: null, busy: key };
      setConfirming(null);
      setBusy(key);
      setError(null);
      position.current = flat.findIndex((item) => hunkKey(item) === key);
      void actOnHunk(sessionId, hunk.path, hunk, action, staging.current)
        .then(() => {
          setComments((current) => {
            if (!current.has(key)) return current;
            const next = new Map(current);
            next.delete(key);
            return next;
          });
          reload();
        })
        .catch((cause) => setError(messageFromError(cause)))
        .finally(() => setBusy(null));
    },
    [flat, reload, sessionId, setError],
  );

  const saveComment = (hunk: ReviewedHunk, text: string) => {
    const key = hunkKey(hunk);
    setComments((current) => {
      const next = new Map(current);
      if (text.trim()) next.set(key, commentOn(hunk, text));
      else next.delete(key);
      return next;
    });
    setCommenting(null);
    requestAnimationFrame(() =>
      document.querySelector<HTMLElement>(`[data-hunk="${CSS.escape(key)}"]`)?.focus(),
    );
  };

  const sendComments = () => {
    setError(null);
    const sent = [...comments.values()];
    void askForFix(sessionId, sent)
      .then((how) => {
        // The same comments teach the project's rules (lot C8.5): best
        // effort, proposed in the review, never applied in silence.
        void learnFromFixRequest(sessionId, sent).catch(() => undefined);
        setComments(new Map());
        setNotice(
          how === "sent"
            ? t("Your comments were sent to the assistant.")
            : t("Your comments are in the composer, to send once the assistant is done."),
        );
      })
      .catch((cause) => setError(messageFromError(cause)));
  };

  /** Whether the person is in the review: the focus or the last click is
   * in the panel. */
  const owns = useRef(false);
  useEffect(() => {
    const root = scope?.current;
    if (!root) return;
    owns.current = root.contains(document.activeElement);
    const pointer = (event: PointerEvent) => {
      owns.current = event.target instanceof Node && root.contains(event.target);
    };
    const focusIn = (event: FocusEvent) => {
      const target = event.target;
      if (!(target instanceof Node) || target === document.body) return;
      owns.current = root.contains(target);
    };
    document.addEventListener("pointerdown", pointer, true);
    document.addEventListener("focusin", focusIn, true);
    return () => {
      document.removeEventListener("pointerdown", pointer, true);
      document.removeEventListener("focusin", focusIn, true);
    };
  }, [scope]);

  const onKey = useRef<(event: KeyboardEvent) => void>(() => undefined);
  onKey.current = (event: KeyboardEvent) => {
    if (event.metaKey || event.ctrlKey || event.altKey || typing(event.target)) return;
    const root = scope?.current;
    if (root) {
      const inside = event.target instanceof Node && root.contains(event.target);
      // A part acted on leaves with the focus it held: the page has it
      // until the next part takes it, and the review still owns the keys.
      const lost = event.target === document.body || event.target === document.documentElement;
      if (!inside && !(lost && owns.current)) return;
    }
    const { focused, busy } = live.current;
    const current = flat.findIndex((hunk) => hunkKey(hunk) === focused);
    const hunk = current >= 0 ? flat[current] : undefined;
    switch (event.key.toLowerCase()) {
      case "j":
        focus(step(current, flat.length, 1));
        break;
      case "k":
        focus(step(current, flat.length, -1));
        break;
      case "a":
        if (!hunk || busy) return;
        act(hunk, "keep");
        break;
      case "r":
        if (!hunk || busy) return;
        act(hunk, "revert");
        break;
      case "c":
        if (!hunk) return;
        setCommenting(hunkKey(hunk));
        break;
      default:
        return;
    }
    event.preventDefault();
  };
  useEffect(() => {
    const listener = (event: KeyboardEvent) => onKey.current(event);
    window.addEventListener("keydown", listener);
    return () => window.removeEventListener("keydown", listener);
  }, []);

  return {
    byPath,
    flat,
    hideShape,
    setHideShape,
    stageKept,
    setStageKept,
    focused,
    focus,
    confirming,
    commenting,
    setCommenting,
    comments,
    saveComment,
    sendComments,
    busy,
    act,
    notice,
    open,
  };
}

export type HunkReviewState = ReturnType<typeof useHunkReview>;

function CommentEditor({
  initial,
  onSave,
  onCancel,
}: {
  initial: string;
  onSave: (text: string) => void;
  onCancel: () => void;
}) {
  const [text, setText] = useState(initial);
  return (
    <div className="code-hunk-comment-editor">
      <textarea
        // biome-ignore lint/a11y/noAutofocus: the person pressed C to write here
        autoFocus
        value={text}
        rows={3}
        aria-label={t("Your comment on this part")}
        placeholder={t("What should the assistant change here?")}
        onChange={(event) => setText(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) {
            event.preventDefault();
            onSave(text);
          }
        }}
      />
      <div className="code-hunk-comment-actions">
        <button type="button" className="btn btn-ghost" onClick={onCancel}>
          {t("Cancel")}
        </button>
        <button type="button" className="btn btn-secondary" onClick={() => onSave(text)}>
          {t("Add the comment")}
        </button>
      </div>
    </div>
  );
}

/** One file's hunks. */
export function FileHunks({ path, review }: { path: string; review: HunkReviewState }) {
  const hunks = review.byPath.get(path) ?? [];
  const shown = visibleHunks(hunks, review.hideShape);
  const hidden = hunks.length - shown.length;
  return (
    <div className="code-hunks">
      {hidden > 0 ? (
        <p className="code-review-note">
          {hidden === 1
            ? t("1 shape change hidden")
            : t("{count} shape changes hidden", { count: hidden })}
        </p>
      ) : null}
      {shown.map((hunk) => {
        const key = hunkKey(hunk);
        const comment = review.comments.get(key);
        // Any action under way holds every button (one at a time).
        const busy = review.busy !== null;
        return (
          <section
            key={key}
            className="code-hunk"
            data-hunk={key}
            data-risk={hunk.risk}
            data-focused={review.focused === key ? "true" : undefined}
            // A hunk is where the keyboard review stands: it takes the focus.
            tabIndex={review.focused === key ? 0 : -1}
            aria-label={t("Change at {header}", { header: hunk.header })}
            onFocus={() => {
              if (review.focused !== key) review.focus(review.flat.indexOf(hunk));
            }}
          >
            <div className="code-hunk-head">
              <code className="code-hunk-header">{hunk.header}</code>
              <span className="code-hunk-risk" data-risk={hunk.risk} title={riskTitle(hunk)}>
                {riskLabel(hunk.risk)}
              </span>
              <span className="code-hunk-actions">
                <button
                  type="button"
                  className="btn btn-ghost"
                  disabled={busy}
                  aria-label={t("Keep this part")}
                  onClick={() => review.act(hunk, "keep")}
                >
                  <IconCheckmark1Small size={14} aria-hidden />
                  {t("Keep")}
                </button>
                <button
                  type="button"
                  className="btn btn-ghost code-review-revert"
                  disabled={busy}
                  data-confirming={review.confirming === key ? "true" : undefined}
                  aria-label={
                    review.confirming === key ? t("Revert this part?") : t("Revert this part")
                  }
                  onClick={() => review.act(hunk, "revert")}
                >
                  <IconArrowUndoUp size={14} aria-hidden />
                  {review.confirming === key ? t("Revert this part?") : t("Revert")}
                </button>
                <button
                  type="button"
                  className="btn btn-ghost"
                  aria-pressed={review.commenting === key}
                  aria-label={t("Comment on this part")}
                  onClick={() => review.setCommenting(review.commenting === key ? null : key)}
                >
                  <IconBubbleText size={14} aria-hidden />
                  {comment ? t("Edit the comment") : t("Comment")}
                </button>
              </span>
            </div>
            <HunkDiff hunk={hunk} />
            {review.commenting === key ? (
              <CommentEditor
                initial={comment?.text ?? ""}
                onSave={(text) => review.saveComment(hunk, text)}
                onCancel={() => review.setCommenting(null)}
              />
            ) : comment ? (
              <p className="code-hunk-comment">{comment.text}</p>
            ) : null}
          </section>
        );
      })}
    </div>
  );
}

/** The review's controls: what the keys do, and "Hide shape changes". */
export function HunkReviewBar({ review }: { review: HunkReviewState }) {
  return (
    <div className="code-hunk-bar">
      <label className="code-hunk-toggle">
        <input
          type="checkbox"
          checked={review.hideShape}
          onChange={(event) => review.setHideShape(event.target.checked)}
        />
        {t("Hide shape changes")}
      </label>
      <label
        className="code-hunk-toggle"
        title={t(
          "Each part you keep is also staged in the repository, ready to commit from the git panel.",
        )}
      >
        <input
          type="checkbox"
          checked={review.stageKept}
          onChange={(event) => review.setStageKept(event.target.checked)}
        />
        {t("Stage what I keep")}
      </label>
      <p className="code-hunk-keys">
        <span>
          <kbd>J</kbd> <kbd>K</kbd> {t("Move")}
        </span>
        <span>
          <kbd>A</kbd> {t("Keep")}
        </span>
        <span>
          <kbd>R</kbd> {t("Revert")}
        </span>
        <span>
          <kbd>C</kbd> {t("Comment")}
        </span>
      </p>
      {review.notice ? (
        <p className="code-review-note" role="status">
          {review.notice}
        </p>
      ) : null}
    </div>
  );
}
