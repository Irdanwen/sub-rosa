// The code parity matrix (docs/parity/code.md) is a promise the repository
// keeps while the 2026-10-23 code plan runs: every row has a status and
// something to point at, an open row names the lot that closes it, and the
// number of open rows only goes down.

import { describe, expect, it } from "vitest";
import matrix from "../../docs/parity/code.md?raw";

const STATUSES = new Set(["done", "hidden", "partial", "todo", "adapted", "refused", "external"]);
const OPEN = new Set(["hidden", "partial", "todo"]);
const COMPETITOR = new Set(["yes", "partial", "no"]);

// Lower this as lots ship; the plan is finished at zero. 37 since lot C8.2
// added a row the plan's fifty did not have (a run's signed provenance,
// idea 1), open for what it does not cover yet: a new row, not a reopened
// one. 38 since lot C8.8 did the same (a run shared and replayed, idea 11):
// open for the trial on a second Mac and what it does not record yet. 39
// since lot C8.9 did the same (assets made in the run, idea 12): open for
// the person's review of a real app's set and the CLI's road. 40 since the
// merge of the lots that each added a row on their own branch (C8.5's learned
// rules, C8.6's router, C8.9's assets): each branch was right at its own
// ceiling, the merged matrix has 59 rows and 40 open, none of them reopened.
// The ceiling is the real count, checked row by row after the suivis merge
// (2026-12-01): C8.5's learned rules, C8.6's router and C8.9's assets each
// name an `Open:` clause (a gate with a person on real reviews, the paid
// bench, a real app's icon set, the CLI) that no commit of the merged branch
// does, so the three stay open. 36 since the audit of 2026-12-03 found six
// rows of palier P0 to P5 still `todo` for lots that had shipped (C0.1, C0.2,
// C2.2, C2.4, C2.5, C5.1): four closed, two moved to `partial` with what is
// open, the matrix has 60 rows and 36 open.
const OPEN_CEILING = 36;

type Row = { what: string; competitors: string[]; status: string; where: string };

function rows(): Row[] {
  return matrix
    .split("\n")
    .filter((line) => line.startsWith("| ") && !line.startsWith("| Capability |"))
    .map((line) => line.split("|").map((cell) => cell.trim()))
    .map((cells) => ({
      what: cells[1],
      competitors: cells.slice(2, 5),
      status: cells[5],
      where: cells[6],
    }));
}

describe("the code parity matrix", () => {
  it("has a known status and a reference on every row", () => {
    const table = rows();
    expect(table.length).toBeGreaterThanOrEqual(50);
    for (const row of table) {
      expect([row.what, STATUSES.has(row.status)]).toEqual([row.what, true]);
      expect([row.what, row.competitors.every((cell) => COMPETITOR.has(cell))]).toEqual([
        row.what,
        true,
      ]);
      expect([row.what, /C\d\.\d|#\d+|ADR-\d{4}|\.md\)/.test(row.where)]).toEqual([row.what, true]);
    }
  });

  it("names the lot that closes every open row", () => {
    for (const row of rows().filter((r) => OPEN.has(r.status))) {
      expect([row.what, /C\d\.\d/.test(row.where)]).toEqual([row.what, true]);
    }
  });

  // Lot C6.3, pass 2 (M2): the voice failed its gate (idea 7), and the
  // matrix says it is an experiment, with the measure, until it passes.
  it("says the phone's voice is an experiment, with its measure", () => {
    const phone = rows().find((row) => row.what === "Following the work from the phone");
    expect(phone?.where).toMatch(/voice: experimental/);
    expect(phone?.where).toMatch(/50 %/);
    expect(phone?.where).not.toMatch(/open: the screens/);
  });

  it("only ever closes rows", () => {
    const open = rows().filter((row) => OPEN.has(row.status)).length;
    expect(open).toBeLessThanOrEqual(OPEN_CEILING);
  });
});
