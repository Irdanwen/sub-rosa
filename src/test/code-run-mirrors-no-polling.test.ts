import { describe, expect, it } from "vitest";

// A run mirror reaches the phone by the account's long wait, never by a
// clock (ADR-0130, ADR-0109, ADR-0018). The mirror's writer and reader in
// Rust hold no timer, and any screen that reads the mirrors re-reads them
// when a synchronisation pass says something arrived, never on an interval.
//
// Sources are read through Vite (import.meta.glob), never node:fs: the test
// tsconfig has no @types/node.
const frontend = import.meta.glob("../**/*.{ts,tsx}", {
  query: "?raw",
  import: "default",
  eager: true,
});
const mirror = import.meta.glob("../../src-tauri/src/code/mirror.rs", {
  query: "?raw",
  import: "default",
  eager: true,
});

const COMMAND = "code_run_mirrors_list";

describe("run mirrors are waited for, never polled", () => {
  it("the Rust mirror keeps no clock", () => {
    const sources = Object.values(mirror).map(String);
    expect(sources).toHaveLength(1);
    const code = sources[0].split("#[cfg(test)]")[0];
    for (const clock of ["interval(", "sleep(", "Instant::now", "loop {"]) {
      expect(code.includes(clock), clock).toBe(false);
    }
  });

  it("a screen that reads the mirrors re-reads them on the sync event, not on a timer", () => {
    const readers = Object.entries(frontend).filter(
      ([key, raw]) => !key.startsWith("./") && String(raw).includes(COMMAND),
    );
    for (const [key, raw] of readers) {
      const text = String(raw);
      expect(/setInterval\s*\(/.test(text), `${key} polls`).toBe(false);
      expect(/setTimeout\s*\(/.test(text), `${key} re-arms a timer`).toBe(false);
      expect(
        text.includes("ACCOUNT_SYNC_UPDATED_EVENT") || text.includes("subrosa://sync-updated"),
        `${key} does not listen to the synchronisation`,
      ).toBe(true);
    }
  });
});
