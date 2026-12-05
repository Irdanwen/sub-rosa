import { IconMicrophone } from "central-icons/IconMicrophone";
import { useEffect, useRef, useState } from "react";
import { intlLocale, t } from "../../../../lib/i18n";
import { messageFromError } from "../../../../lib/errors";
import {
  mobileDictationCancel,
  mobileDictationStart,
  mobileDictationStop,
} from "../../../../lib/tauri";
import {
  type ApprovalRequest,
  type PhoneTurn,
  type RunMirror,
  type SandboxState,
  answerPilot,
  changedFiles,
  decideApproval,
  digestSteps,
  formatUsd,
  intentParts,
  isIntent,
  isStopUtterance,
  listApprovalRequests,
  listPhoneTurns,
  listRunMirrors,
  liveRequests,
  sandboxState,
  sayToRun,
  stopRun,
  turnState,
  useSupervised,
} from "../../../../lib/code/supervision";
import { EmptyState } from "../../../ui/EmptyState";
import { StackHeader } from "../../StackHeader";
import { phaseLabel } from "./CodeRunsScreen";
import { TeamPhone } from "./TeamPhone";

function clock(at: string) {
  const date = new Date(at);
  if (Number.isNaN(date.getTime())) return "";
  return date.toLocaleTimeString(intlLocale(), { hour: "2-digit", minute: "2-digit" });
}

/** What the run's device says of its sandbox (lot C6.4): a warning when it
 * works without one, a plain word when its device did not say, nothing
 * when its device reports one. Never "sandboxed" for what was not said. */
function SandboxNote({ state }: { state: SandboxState }) {
  if (state === "none") {
    return (
      <p className="code-phone-banner code-phone-banner-text" role="note">
        {t("Without a sandbox: the agent has the service's rights on this machine.")}
      </p>
    );
  }
  if (state === "unknown") {
    return (
      <p className="code-phone-card-note">
        {t("Its device did not say whether the agent works in a sandbox.")}
      </p>
    );
  }
  return null;
}

/** An approval the run waits on: the command as the desk judged it, or the
 * word that it is decided at the desk. Its sandbox is read from the mirror
 * of the run the request names, never from the screen's run. */
function ApprovalCard({
  request,
  sandbox,
  busy,
  biometric,
  onDecide,
}: {
  request: ApprovalRequest;
  sandbox: SandboxState;
  busy: boolean;
  biometric: boolean;
  onDecide: (choice: "once" | "deny") => void;
}) {
  return (
    <section className="code-phone-card" aria-label={t("Approval")}>
      <p className="code-phone-card-kicker">{t("Asks to run")}</p>
      <SandboxNote state={sandbox} />
      {request.status === "desk_only" ? (
        <p className="code-phone-card-text">{t("Decide this one on your Mac.")}</p>
      ) : (
        <>
          <pre className="code-phone-command">{request.summary}</pre>
          {request.answeredHere ? (
            <p className="code-phone-card-note">{t("Answered. Waiting for your Mac.")}</p>
          ) : (
            <div className="code-phone-actions">
              <button
                type="button"
                className="code-phone-primary"
                disabled={busy}
                onClick={() => onDecide("once")}
              >
                {biometric ? t("Approve with Face ID") : t("Approve")}
              </button>
              <button
                type="button"
                className="code-phone-secondary"
                disabled={busy}
                onClick={() => onDecide("deny")}
              >
                {t("Refuse")}
              </button>
            </div>
          )}
          <p className="code-phone-card-note">
            {t(
              "This phone's key signs exactly this command, for this run and this step, until it expires. A replay or a changed command is refused.",
            )}
          </p>
        </>
      )}
    </section>
  );
}

/** The intent the run stated before it acts on what the phone said. */
function IntentCard({
  request,
  busy,
  biometric,
  canSpeak,
  onSpeak,
  onDecide,
}: {
  request: ApprovalRequest;
  busy: boolean;
  biometric: boolean;
  canSpeak: boolean;
  onSpeak: (text: string) => void;
  onDecide: (choice: "once" | "deny") => void;
}) {
  if (request.status === "desk_only") {
    return (
      <section className="code-phone-card" aria-label={t("Its intent")}>
        <p className="code-phone-card-kicker">{t("Its intent")}</p>
        <p className="code-phone-card-text">
          {t(
            "Its reply said more than its intent and its files, or cannot be shown here whole: nothing here can confirm it. Read it on your Mac, or stop the turn.",
          )}
        </p>
      </section>
    );
  }
  const { sentence, files } = intentParts(request.summary);
  const spoken =
    files.length > 0
      ? t("{sentence} Files: {files}.", { sentence, files: files.join(", ") })
      : sentence;
  return (
    <section className="code-phone-card" aria-label={t("Its intent")}>
      <p className="code-phone-card-kicker">{t("Its intent")}</p>
      <p className="code-phone-intent">{sentence}</p>
      {files.length > 0 ? (
        <ul className="code-phone-files" aria-label={t("Files it says it will change")}>
          {files.map((file) => (
            <li key={file}>{file}</li>
          ))}
        </ul>
      ) : (
        <p className="code-phone-card-note">{t("It names no file to change.")}</p>
      )}
      <p className="code-phone-card-note">
        {t(
          "Confirming hands it exactly this sentence and this list. Nothing limits it to these files: review the diff on your Mac.",
        )}
      </p>
      {request.answeredHere ? (
        <p className="code-phone-card-note">{t("Answered. Waiting for your Mac.")}</p>
      ) : (
        <div className="code-phone-actions">
          <button
            type="button"
            className="code-phone-primary"
            disabled={busy}
            onClick={() => onDecide("once")}
          >
            {biometric ? t("Confirm with Face ID") : t("Confirm")}
          </button>
          <button
            type="button"
            className="code-phone-secondary"
            disabled={busy}
            onClick={() => onDecide("deny")}
          >
            {t("Refuse and correct")}
          </button>
          {canSpeak ? (
            <button
              type="button"
              className="code-phone-secondary"
              disabled={busy}
              onClick={() => onSpeak(spoken)}
            >
              {t("Read aloud")}
            </button>
          ) : null}
        </div>
      )}
    </section>
  );
}

/**
 * One run another device runs (lot C6.3): where it stands, what it waits
 * on, what it changed, and a way to talk to it. Every answer is signed by
 * this phone's approval key; the Mac checks it before anything reaches the
 * run. Read on mount and again when the synchronisation brings something.
 */
export function CodeRunScreen({
  runId,
  onBack,
  onOpenKeys,
  speak,
  biometric = false,
}: {
  runId: string;
  onBack: () => void;
  onOpenKeys: () => void;
  speak?: (text: string) => Promise<string | null>;
  /** Whether this phone's key asks for Face ID (iOS): said on the buttons
   * only then. */
  biometric?: boolean;
}) {
  const mirrors = useSupervised<RunMirror[]>(listRunMirrors, []);
  const requests = useSupervised<ApprovalRequest[]>(listApprovalRequests, []);
  const turns = useSupervised<PhoneTurn[]>(() => listPhoneTurns(runId), []);
  const [draft, setDraft] = useState("");
  const [busy, setBusy] = useState(false);
  const [listening, setListening] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const spokeBy = useRef(false);
  const lastSpoken = useRef<string | null>(null);
  const audio = useRef<HTMLAudioElement | null>(null);
  const field = useRef<HTMLTextAreaElement | null>(null);

  const run = mirrors.data.find((m) => m.runId === runId);
  const live = liveRequests(requests.data, runId);
  const approvals = live.filter((r) => !isIntent(r));
  const intent = live.find(isIntent);
  const steps = run ? digestSteps(run.steps) : [];
  const files = changedFiles(steps);
  const running = run?.status === "running";
  const working = running && run?.phase === "working";

  async function readAloud(text: string) {
    if (!speak) return;
    try {
      const url = await speak(text);
      if (!url) return;
      audio.current?.pause();
      audio.current = new Audio(url);
      await audio.current.play();
    } catch {
      setNotice(t("It could not be read aloud. Read it on the screen."));
    }
  }

  // A new intent is read aloud when the instruction was dictated: the
  // person walking hears what the run understood.
  const intentId = intent?.status === "open" ? intent.id : null;
  useEffect(() => {
    if (!intentId || !intent || lastSpoken.current === intentId || !spokeBy.current) return;
    lastSpoken.current = intentId;
    const { sentence, files: named } = intentParts(intent.summary);
    void readAloud(
      named.length > 0
        ? t("{sentence} Files: {files}.", { sentence, files: named.join(", ") })
        : sentence,
    );
  });

  useEffect(
    () => () => {
      audio.current?.pause();
      void mobileDictationCancel().catch(() => {});
    },
    [],
  );

  async function act(work: () => Promise<unknown>, done: string) {
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      await work();
      setNotice(done);
      await Promise.all([requests.reload(), turns.reload()]);
    } catch (failure) {
      setError(messageFromError(failure));
    } finally {
      setBusy(false);
    }
  }

  const decide = (request: ApprovalRequest, choice: "once" | "deny") =>
    act(
      () => decideApproval(request.id, choice),
      choice === "once"
        ? t("Sent. Your Mac checks it, then applies it.")
        : t("Refused. Your Mac is told."),
    );

  const correct = (request: ApprovalRequest) =>
    act(async () => {
      await decideApproval(request.id, "deny");
      field.current?.focus();
    }, t("Not confirmed. Say what it should do instead."));

  const send = (text: string) =>
    act(async () => {
      await sayToRun(runId, text);
      setDraft("");
    }, t("Sent. Your Mac checks it, then gives it to the run: its state shows below."));

  /** The pilot's question answered by a signed gesture (lot C7.6): the
   * team's own panel keeps the error, and the lists read again. */
  const answerTeam = async (ask: { n: number; q: number }, text: string) => {
    await answerPilot(runId, ask.n, ask.q, text);
    await Promise.all([requests.reload(), turns.reload()]);
  };
  const lastAnswer = turns.data.find((turn) => turn.kind === "phone_answer");

  const stop = () =>
    act(
      () => stopRun(runId),
      t("Stop sent. The run stays held until your Mac confirms the turn was interrupted."),
    );

  async function dictate() {
    if (!listening) {
      setError(null);
      try {
        await mobileDictationStart();
        setListening(true);
      } catch (failure) {
        setError(messageFromError(failure));
      }
      return;
    }
    setListening(false);
    try {
      const result = await mobileDictationStop({});
      const heard = result.text.trim();
      if (!heard) return;
      spokeBy.current = true;
      if (working && isStopUtterance(heard)) {
        await stop();
        return;
      }
      setDraft(heard);
    } catch (failure) {
      setError(messageFromError(failure));
    }
  }

  if (mirrors.loaded && !run) {
    return (
      <div className="mobile-screen-root code-phone">
        <StackHeader title={t("Code run")} onBack={onBack} />
        <div className="mobile-settings-scroll">
          <EmptyState
            size="compact"
            title={t("This run is no longer here")}
            description={t("It was deleted on its device, or not synchronised yet.")}
          />
        </div>
      </div>
    );
  }

  return (
    <div className="mobile-screen-root code-phone">
      <StackHeader title={run?.title || run?.project || t("Code run")} onBack={onBack} />
      <div className="mobile-settings-scroll">
        {run ? (
          <section className="code-phone-status" aria-label={t("Where it stands")}>
            <p className="code-phone-phase-large">
              {phaseLabel(run, approvals.some((r) => r.status === "open") || Boolean(intent))}
            </p>
            <p className="code-phone-run-meta">
              {run.project ? <span>{run.project}</span> : null}
              <span>{t("Step {count}", { count: run.stepCount })}</span>
              <span>
                {run.budgetUsd
                  ? t("{spent} of {budget}", {
                      spent: formatUsd(run.spentUsd),
                      budget: formatUsd(run.budgetUsd),
                    })
                  : formatUsd(run.spentUsd)}
              </span>
              <span>{t("Updated at {time}", { time: clock(run.updatedAt) })}</span>
            </p>
            <SandboxNote state={sandboxState(run)} />
          </section>
        ) : null}
        {run?.team ? (
          <TeamPhone
            team={run.team}
            onAnswer={run.here ? undefined : answerTeam}
            answerState={
              lastAnswer && lastAnswer.outcome !== "answered" ? turnState(lastAnswer) : null
            }
          />
        ) : null}

        {approvals.map((request) => (
          <ApprovalCard
            key={request.id}
            request={request}
            sandbox={sandboxState(mirrors.data.find((m) => m.runId === request.runId))}
            busy={busy}
            biometric={biometric}
            onDecide={(choice) => void decide(request, choice)}
          />
        ))}
        {intent ? (
          <IntentCard
            request={intent}
            busy={busy}
            biometric={biometric}
            canSpeak={Boolean(speak)}
            onSpeak={(text) => void readAloud(text)}
            onDecide={(choice) =>
              void (choice === "once" ? decide(intent, "once") : correct(intent))
            }
          />
        ) : null}

        {steps.length > 0 ? (
          <section className="code-phone-section" aria-label={t("What it changed")}>
            <h2 className="code-phone-section-title">{t("What it changed")}</h2>
            {files.length > 0 ? (
              <p className="code-phone-card-note">
                {t("Recent files: {files}", { files: files.slice(0, 8).join(", ") })}
              </p>
            ) : null}
            <ul className="code-phone-steps">
              {steps.slice(0, 8).map((step) => (
                <li key={step.n} className="code-phone-step">
                  <span className="code-phone-step-head">
                    {t("Step {count}", { count: step.n })}
                    {step.tool ? ` · ${step.tool}` : ""}
                    {step.costUsd ? ` · ${formatUsd(step.costUsd)}` : ""}
                  </span>
                  <span className="code-phone-step-files">
                    {step.names.length === 0
                      ? t("{count} files", { count: step.files })
                      : step.files > step.names.length
                        ? t("{names} and {count} more", {
                            names: step.names.join(", "),
                            count: step.files - step.names.length,
                          })
                        : step.names.join(", ")}
                  </span>
                </li>
              ))}
            </ul>
            <p className="code-phone-card-note">
              {t("The diff itself stays on your Mac: open the run there to review each change.")}
            </p>
          </section>
        ) : null}

        {running ? (
          <section className="code-phone-section" aria-label={t("Talk to the agent")}>
            <h2 className="code-phone-section-title">{t("Talk to the agent")}</h2>
            {run?.phase !== "idle" ? (
              <button
                type="button"
                className="code-phone-stop"
                disabled={busy}
                onClick={() => void stop()}
              >
                {t("Stop the turn")}
              </button>
            ) : null}
            <textarea
              ref={field}
              className="code-phone-field"
              value={draft}
              rows={3}
              placeholder={working ? t("Say stop to interrupt it.") : t("What should it do next?")}
              onChange={(event) => setDraft(event.target.value)}
              aria-label={t("Instruction")}
            />
            <div className="code-phone-actions">
              <button
                type="button"
                className="code-phone-secondary code-phone-mic"
                data-listening={listening ? "true" : undefined}
                aria-pressed={listening}
                onClick={() => void dictate()}
                disabled={busy}
              >
                <IconMicrophone size={18} aria-hidden />
                {listening ? t("Finish") : t("Dictate")}
                <span className="code-phone-experimental">{t("Experimental")}</span>
              </button>
              <button
                type="button"
                className="code-phone-primary"
                disabled={busy || draft.trim().length === 0 || working}
                onClick={() => void send(draft.trim())}
              >
                {biometric ? t("Send with Face ID") : t("Send")}
              </button>
            </div>
            <p className="code-phone-card-note">
              {t(
                "Dictation is an experiment: it often mishears file names and code words, so read the text before you send it.",
              )}
            </p>
            <p className="code-phone-card-note">
              {t(
                "Before its tools may change anything, the agent says what it will do and which files it means to touch, and waits for you. Commands it already started keep running. With no answer in 45 minutes, its turn is stopped.",
              )}
            </p>
            {turns.data.length > 0 ? (
              <ul className="code-phone-turns" aria-label={t("Sent from this phone")}>
                {turns.data.slice(0, 5).map((turn) => (
                  <li key={turn.id}>
                    <span>
                      {turn.kind === "phone_stop" ? t("Stop") : turn.text}
                      <span className="code-phone-turn-state">{turnState(turn)}</span>
                    </span>
                    <time>{clock(turn.createdAt)}</time>
                  </li>
                ))}
              </ul>
            ) : null}
          </section>
        ) : null}

        {error ? (
          <p
            className="mobile-settings-footnote mobile-settings-result"
            data-ok="false"
            role="alert"
          >
            {error}
            {error.includes(t("Set up approvals on this device first.")) ? (
              <>
                {" "}
                <button type="button" className="code-phone-link" onClick={onOpenKeys}>
                  {t("Set up approvals")}
                </button>
              </>
            ) : null}
          </p>
        ) : null}
        {notice ? (
          <p className="mobile-settings-footnote" role="status">
            {notice}
          </p>
        ) : null}
      </div>
    </div>
  );
}
