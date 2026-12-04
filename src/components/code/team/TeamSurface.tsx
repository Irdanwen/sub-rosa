import "../../../styles/code-team.css";
import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useState, useSyncExternalStore } from "react";
import { messageFromError } from "../../../lib/errors";
import { t } from "../../../lib/i18n";
import {
  TEAM_CHANGED_EVENT,
  TEAM_EVENT,
  type TeamView,
  type TeamWait,
  teamDecide,
  teamModelCatalog,
  teamStatus,
  waitingFor,
} from "../../../lib/code/team";
import { installCommandExecutor } from "../../../lib/code/team-executor";
import { holdTeamLease, leaseHeldElsewhere, watchLease } from "../../../lib/code/team-lease";
import { useTeamTurnState } from "../../../lib/code/team-turns";
import type { VeniceModelDto } from "../../../lib/tauri";
import { TeamLanes } from "./TeamLanes";
import { TeamPilot } from "./TeamPilot";
import { TeamQueue } from "./TeamQueue";
import { TeamRoleBar } from "./TeamRoleBar";
import { TeamStart } from "./TeamStart";
import { TeamVerdict } from "./TeamVerdict";

function statusText(view: TeamView): string {
  switch (view.status) {
    case "running":
      return t("The team is working.");
    case "waiting":
      return waitingFor(view)?.kind === "answer"
        ? t("The pilot is waiting for your answer.")
        : t("The pilot is waiting for a decision.");
    case "stopped":
      return t("The team was stopped.");
    case "finished":
      return t("The team finished.");
    default:
      return t("The team stopped and said why.");
  }
}

/** What the team waits for, in the person's words and with its cause. The
 * desktop's loop says it (its event, then one read), never a clock here. */
function waitText(wait: TeamWait): string {
  // The reason is a sentence the backend catalog knows when the app knows
  // the cause (said in the person's language), or what the refusal said.
  if (wait.kind === "start") {
    return t(
      "The team's next turn could not start yet, and nothing was billed. It will be tried again. Reason: {why}",
      { why: t(wait.why) },
    );
  }
  if (wait.kind === "runtime") {
    return t(
      "The agent runtime does not start, so the team's next turn cannot begin. Nothing was billed. It is tried again a few times, then the team stops. Reason: {why}",
      { why: t(wait.why) },
    );
  }
  if (wait.kind === "refused") {
    return t(
      "The team's next turn cannot start, and waiting will not change that. Nothing was billed. After a few tries the team stops. Reason: {why}",
      { why: t(wait.why) },
    );
  }
  if (wait.team > 0) {
    return t(
      "Another turn of a team is running, and a team holds only one place. The next turn starts as soon as it ends.",
    );
  }
  if (wait.chats >= 2) {
    return t(
      "Two chats in Code mode hold the places. The team's next turn starts as soon as one of them ends. You can turn Code mode off in one of them.",
    );
  }
  return t("No place is free for the team's next turn yet. It starts as soon as one is.");
}

/**
 * The team's surface on the desktop (lot C7.6, plan section 8): the bar of
 * the roles, the queue, the pilot, the folded lanes, the verdict.
 *
 * It reads the rows and hears two events; it holds no phase and no timer.
 * The state is read again when the window mounts, when either event says
 * something moved, when the window comes back to the front, and after each
 * gesture of the person. A view it cannot read whole is not shown in part.
 */
export function TeamSurface({ mandateId }: { mandateId: string }) {
  const [view, setView] = useState<TeamView | null>(null);
  const [loaded, setLoaded] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [catalog, setCatalog] = useState<VeniceModelDto[] | null>(null);
  const turns = useTeamTurnState();

  const read = useCallback(async () => {
    try {
      setView(await teamStatus(mandateId));
      setError(null);
    } catch (cause) {
      setError(messageFromError(cause));
    } finally {
      setLoaded(true);
    }
  }, [mandateId]);

  useEffect(() => {
    void read();
    void teamModelCatalog().then(setCatalog);
    void installCommandExecutor();
    const release = holdTeamLease();
    const offs = [TEAM_EVENT, TEAM_CHANGED_EVENT].map((name) => listen(name, () => void read()));
    const visible = () => {
      if (document.visibilityState === "visible") void read();
    };
    document.addEventListener("visibilitychange", visible);
    return () => {
      release();
      document.removeEventListener("visibilitychange", visible);
      for (const off of offs) void off.then((stop) => stop());
    };
  }, [read]);

  const elsewhere = useSyncExternalStore(watchLease, leaseHeldElsewhere, () => false);
  if (!loaded) return <p className="team-note">{t("Reading the team.")}</p>;
  if (error) {
    return (
      <p className="team-note" data-tone="danger" role="alert">
        {error}
      </p>
    );
  }
  if (!view) {
    // Nothing to read: either no loop yet, or one this build cannot read.
    return (
      <div className="team-surface">
        <TeamStart mandateId={mandateId} onStarted={() => void read()} />
      </div>
    );
  }
  // What the person looks at first is what the team waits on, when it waits.
  const wanted = selected ?? waitingFor(view)?.taskId;
  const card = view.cards.find((candidate) => candidate.id === wanted) ?? view.cards[0] ?? null;
  const active = view.status === "running" || view.status === "waiting";
  return (
    <div className="team-surface" data-status={view.status}>
      <TeamRoleBar view={view} catalog={catalog} />
      <p className="team-status" role="status">
        {statusText(view)}
        {view.status === "failed" && view.waiting ? ` ${t(view.waiting)}` : ""}
      </p>
      {view.status === "running" && view.waitsFor ? (
        <p className="team-note" data-tone="warning" role="status">
          {waitText(view.waitsFor)}
        </p>
      ) : null}
      {active ? (
        <p className="team-note">
          {t(
            "The team treats this folder as not approved: language servers stay off and git runs without the folder's own settings, whatever you decided for a chat in Code mode.",
          )}
        </p>
      ) : null}
      {elsewhere ? (
        <p className="team-note" data-tone="warning" role="status">
          {t(
            "This team's turns are followed in another window. Close it, then come back to this one to take over.",
          )}
        </p>
      ) : null}
      {turns.unmade.length > 0 ? (
        <p className="team-note" data-tone="warning" role="status">
          {t(
            "This window cannot make the team's turns, so the team waits. Nothing was billed for them.",
          )}
        </p>
      ) : null}
      <div className="team-columns">
        <TeamQueue view={view} selected={card?.id ?? null} onSelect={setSelected} />
        {card ? (
          <div className="team-detail">
            <TeamPilot view={view} card={card} onChanged={() => void read()} />
            <TeamLanes view={view} taskId={card.id} />
          </div>
        ) : null}
      </div>
      <TeamVerdict mandateId={mandateId} />
      {active ? (
        <div className="team-actions">
          <button
            type="button"
            className="btn btn-ghost"
            disabled={view.status !== "waiting"}
            onClick={() => {
              if (view.status !== "waiting") return;
              void teamDecide(mandateId, "stop").then(read, (cause) =>
                setError(messageFromError(cause)),
              );
            }}
          >
            {t("Stop the team")}
          </button>
          {view.status === "running" ? (
            <p className="team-note">{t("You can stop the team when it next waits for you.")}</p>
          ) : null}
        </div>
      ) : null}
    </div>
  );
}
