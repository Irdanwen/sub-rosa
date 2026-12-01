import { describe, expect, it } from "vitest";
import events from "../lib/code/team-events.json";
import report from "../lib/code/fixtures/team-turn-report.v1.json";
import request from "../lib/code/fixtures/team-turn-request.v1.json";
import view from "../lib/code/fixtures/team-view.v1.json";
import digest from "../lib/code/fixtures/team-digest.v1.json";
import {
  parsePreview,
  parseTeamDigest,
  parseTeamView,
  parseTurnRequest,
  TEAM_CHANGED_EVENT,
  TEAM_EVENT,
} from "../lib/code/team";
import { labTeamView } from "../dev/code-lab-team";

// The contract between what the orchestrator emits and what the surface
// listens to (lot C7.6). The Rust test reads the same three files and the
// same names; here, the TypeScript side reads the Rust sources too, so a
// name that moves on one side only fails on both. Sources are read through
// Vite (import.meta.glob), never node:fs.
const rust = import.meta.glob(
  "../../src-tauri/src/code/team/{commands.rs,orchestrator/{effects,reader,turns}.rs}",
  { query: "?raw", import: "default", eager: true },
) as Record<string, string>;
const lib = import.meta.glob("../../src-tauri/src/lib.rs", {
  query: "?raw",
  import: "default",
  eager: true,
}) as Record<string, string>;
const surface = import.meta.glob(
  [
    "../lib/code/team.ts",
    "../lib/code/team-turns.ts",
    "../lib/code/team-digest.ts",
    "../lib/code/team-lease.ts",
    "../components/code/team/*.tsx",
    "../components/mobile/screens/code/TeamPhone.tsx",
  ],
  { query: "?raw", import: "default", eager: true },
) as Record<string, string>;

const source = (suffix: string) =>
  Object.entries(rust).find(([key]) => key.endsWith(suffix))?.[1] ?? "";

describe("the names the orchestrator emits", () => {
  it("are the ones the surface listens to", () => {
    expect(source("effects.rs")).toContain(`pub const TEAM_EVENT: &str = "${TEAM_EVENT}";`);
    expect(source("reader.rs")).toContain(
      `pub const TEAM_CHANGED_EVENT: &str = "${TEAM_CHANGED_EVENT}";`,
    );
    expect(events.turn).toBe(TEAM_EVENT);
    expect(events.changed).toBe(TEAM_CHANGED_EVENT);
  });

  it("and every command the surface sends is a command the desktop registers", () => {
    const registered = Object.values(lib)[0] ?? "";
    for (const name of Object.values(events.commands)) {
      expect(source("commands.rs"), name).toMatch(new RegExp(`pub (async )?fn ${name}\\b`));
      // Desktop only: registered once, in the desktop's list.
      const times = registered.split(`code::team::commands::${name},`).length - 1;
      expect(times, name).toBe(1);
    }
  });
});

describe("the shapes", () => {
  it("a turn the orchestrator serializes is a turn the surface reads, field for field", () => {
    expect(parseTurnRequest(request)).not.toBeNull();
    const fields = Object.keys(request).sort();
    const turn = source("turns.rs");
    for (const field of fields) {
      const snake = field.replace(/[A-Z]/g, (c) => `_${c.toLowerCase()}`);
      expect(turn, field).toContain(`pub ${snake}:`);
    }
    expect(parseTurnRequest({ ...request, phase: "teleport" })).toBeNull();
    const { lineId: _lineId, ...without } = request;
    expect(parseTurnRequest(without)).toBeNull();
  });

  it("a report the surface sends names the fields the desktop reads", () => {
    const turn = source("turns.rs");
    for (const field of Object.keys(report)) {
      const snake = field.replace(/[A-Z]/g, (c) => `_${c.toLowerCase()}`);
      expect(turn, field).toContain(`pub ${snake}:`);
    }
  });

  it("the view the desktop serializes is read whole by the surface", () => {
    const parsed = parseTeamView(view);
    expect(parsed).not.toBeNull();
    expect(parsed?.maybeBilledUsd).toBeGreaterThan(0);
    expect(parsed?.lines.some((line) => line.state === "lost")).toBe(true);
    expect(parseTeamView(labTeamView("working"))).not.toBeNull();
  });

  it("a view with a word this build does not know, or a field of the wrong type, is not read", () => {
    expect(parseTeamView({ ...view, status: "dreaming" })).toBeNull();
    expect(parseTeamView({ ...view, spent: { lead: "much" } })).toBeNull();
    expect(parseTeamView({ ...view, lines: [{ ...view.lines[0], state: "maybe" }] })).toBeNull();
    expect(parseTeamView({ ...view, cards: [{ id: 3 }] })).toBeNull();
    expect(parseTeamView(null)).toBeNull();
  });

  it("a preview without its quote is not read", () => {
    expect(parsePreview({ budgetUsd: 3, overBudget: false, cards: 1 })).toBeNull();
  });
});

describe("the team's digest on a run mirror", () => {
  it("the digest the desktop writes is read whole by the phone, as an object or as its text", () => {
    expect(parseTeamDigest(digest)).not.toBeNull();
    expect(parseTeamDigest(JSON.stringify(digest))).not.toBeNull();
  });

  it("a digest from a later build is not read, and shown as not readable, never in part", () => {
    expect(parseTeamDigest({ ...digest, v: 2 })).toBeNull();
    expect(parseTeamDigest({ ...digest, future: 1 })).toBeNull();
    const { ask: _ask, ...without } = digest;
    expect(parseTeamDigest(without)).toBeNull();
    expect(parseTeamDigest({ ...digest, status: "dreaming" })).toBeNull();
    expect(parseTeamDigest({ ...digest, waiting: "decision:task_1" })).toBeNull();
    expect(parseTeamDigest({ ...digest, tasks: [{ ...digest.tasks[0], reply: "x" }] })).toBeNull();
    expect(
      parseTeamDigest({ ...digest, ask: { n: 1, q: 1, text: "a", model: "kimi" } }),
    ).toBeNull();
    expect(parseTeamDigest("not json")).toBeNull();
    expect(parseTeamDigest(null)).toBeNull();
  });
});

describe("what the surface never does", () => {
  // Code only: a comment may name what the code refuses.
  const files = Object.entries(surface).map(
    ([name, text]) =>
      [name, text.replace(/\/\*[\s\S]*?\*\//g, "").replace(/^\s*\/\/.*$/gm, "")] as const,
  );

  it("arms no clock and holds no loop, but the lease's one renewal (ADR-0018)", () => {
    expect(files.length).toBeGreaterThan(8);
    for (const [name, text] of files) {
      expect(text, name).not.toMatch(/setInterval|requestAnimationFrame|while\s*\(true\)/);
      if (name.endsWith("team-lease.ts")) continue;
      expect(text, name).not.toMatch(/setTimeout/);
    }
  });

  it("lets the lease's timer renew the lease and do nothing else", () => {
    const lease = files.find(([name]) => name.endsWith("team-lease.ts"))?.[1] ?? "";
    expect(lease).toContain("setTimeout");
    // The only command it sends is the listen one, and it reads no row.
    expect(lease.match(/events\.commands\.\w+/g)).toEqual(["events.commands.listen"]);
    expect(lease).not.toMatch(/teamStatus|teamLane|teamCards|teamDecide|teamStart|teamReport/);
  });

  it("never turns a model's text into markup or a link", () => {
    for (const [name, text] of files) {
      expect(text, name).not.toMatch(
        /dangerouslySetInnerHTML|innerHTML|insertAdjacentHTML|marked|markdown|Linkify|<a[ >]/i,
      );
    }
  });

  it("keeps no phase logic: it never names a phase to go to", () => {
    for (const [name, text] of files) {
      expect(text, name).not.toMatch(/nextPhase|advance\(|setPhase|phase\s*=\s*"/);
    }
  });
});
