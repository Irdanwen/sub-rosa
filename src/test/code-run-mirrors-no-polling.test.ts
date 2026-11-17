import { describe, expect, it } from "vitest";

// A run mirror reaches the phone by the account's long wait, never by a
// clock (ADR-0130, ADR-0109, ADR-0018). The Rust mirror holds no timer, and
// no module that reads the mirrors (the one that calls the command, and
// every module that imports what it exports, transitively) arms a timer or
// loops: a screen re-reads when `subrosa://sync-updated` says a pass brought
// something.
//
// Sources are read through Vite (import.meta.glob), never node:fs: the test
// tsconfig has no @types/node.
const frontend = import.meta.glob("../**/*.{ts,tsx}", {
  query: "?raw",
  import: "default",
  eager: true,
});
const rust = import.meta.glob("../../src-tauri/src/code/mirror{.rs,/*.rs}", {
  query: "?raw",
  import: "default",
  eager: true,
});

const COMMAND = "code_run_mirrors_list";

/// Modules that also hold timers for other reasons; in them only the
/// statements that touch the mirrors must hold none.
const SHARED_WRAPPERS = new Set(["src/lib/tauri.ts"]);

/// A clock or a loop, however spelled: a timer call, a timer reached by
/// name through an object, an endless loop, an animation frame.
const CLOCK =
  /\bset(Interval|Timeout)\b|\brequestAnimationFrame\b|\b(globalThis|window|self)\s*\[|\bfor\s*\(\s*;\s*;\s*\)|\bwhile\s*\(\s*(true|1)\s*\)|\bsetImmediate\b|\bscheduler\s*\./;

function stripComments(code: string) {
  return code.replace(/\/\*[\s\S]*?\*\//g, "").replace(/(^|[^:"'`])\/\/.*$/gm, "$1");
}

function repoPath(key: string) {
  if (key.startsWith("../../")) return key.slice("../../".length);
  if (key.startsWith("./")) return `src/test/${key.slice("./".length)}`;
  return `src/${key.slice("../".length)}`;
}

function resolve(from: string, spec: string, files: Set<string>) {
  if (!spec.startsWith(".")) return undefined;
  const parts = from.split("/").slice(0, -1);
  for (const piece of spec.split("/")) {
    if (piece === "..") parts.pop();
    else if (piece !== ".") parts.push(piece);
  }
  const base = parts.join("/");
  for (const candidate of [
    base,
    `${base}.ts`,
    `${base}.tsx`,
    `${base}/index.ts`,
    `${base}/index.tsx`,
  ]) {
    if (files.has(candidate)) return candidate;
  }
  return undefined;
}

/// Top-level statements, cut at each line that starts a declaration.
function statements(code: string) {
  return code.split(/\n(?=(?:export\s+)?(?:async\s+)?(?:function|const|let|class)\b)/);
}

function declared(statement: string) {
  const m = statement.match(
    /^(?:export\s+)?(?:async\s+)?(?:function\s*\*?|const|let|class)\s+([A-Za-z_$][\w$]*)/,
  );
  return m?.[1];
}

type Finding = { file: string; reason: string };

/// Every module that reads the mirrors, and what is wrong with each.
function audit(sources: Record<string, string>): { readers: string[]; findings: Finding[] } {
  const files = new Set(Object.keys(sources));
  const code = Object.fromEntries(Object.entries(sources).map(([f, s]) => [f, stripComments(s)]));
  // Names that reach the mirrors, per module that declares them.
  const touching = new Map<string, Set<string>>();
  for (const [file, text] of Object.entries(code)) {
    if (text.includes(COMMAND)) touching.set(file, new Set());
  }
  let grew = true;
  while (grew) {
    grew = false;
    for (const [file, text] of Object.entries(code)) {
      const imported = new Set<string>();
      for (const m of text.matchAll(/import\s+(?:type\s+)?([\s\S]*?)\s+from\s+["']([^"']+)["']/g)) {
        const target = resolve(file, m[2], files);
        const names = target ? touching.get(target) : undefined;
        if (!target || !names) continue;
        const clause = m[1];
        if (/\*\s+as\s+/.test(clause)) {
          imported.add(clause.replace(/.*\*\s+as\s+/, "").trim());
          continue;
        }
        for (const name of names) {
          const local = clause.match(new RegExp(`\\b${name}\\b(?:\\s+as\\s+([\\w$]+))?`));
          if (local) imported.add(local[1] ?? name);
        }
        if (names.size === 0 || /^[A-Za-z_$][\w$]*\s*(,|$)/.test(clause)) {
          const fallback = clause.match(/^([A-Za-z_$][\w$]*)/);
          if (fallback) imported.add(fallback[1]);
        }
      }
      const direct = text.includes(COMMAND);
      if (!direct && imported.size === 0) continue;
      const own = touching.get(file) ?? new Set<string>();
      const before = own.size;
      const reach = [...imported];
      for (const statement of statements(text)) {
        const name = declared(statement);
        if (!name) continue;
        const touches =
          statement.includes(COMMAND) ||
          reach.some((n) => new RegExp(`\\b${n.replace("$", "\\$")}\\b`).test(statement)) ||
          [...own].some((n) => n !== name && new RegExp(`\\b${n}\\b`).test(statement));
        if (touches) own.add(name);
      }
      if (!touching.has(file) || own.size > before) {
        touching.set(file, own);
        grew = true;
      }
    }
  }
  const findings: Finding[] = [];
  for (const file of touching.keys()) {
    const text = code[file];
    if (SHARED_WRAPPERS.has(file)) {
      for (const statement of statements(text)) {
        const name = declared(statement);
        if (name && touching.get(file)?.has(name) && CLOCK.test(statement)) {
          findings.push({ file, reason: `${name} arms a clock` });
        }
      }
    } else if (CLOCK.test(text)) {
      findings.push({ file, reason: "a module that reads the mirrors arms a clock or loops" });
    }
  }
  return { readers: [...touching.keys()].sort(), findings };
}

describe("run mirrors are waited for, never polled", () => {
  it("the Rust mirror keeps no clock", () => {
    const sources = Object.entries(rust);
    expect(sources.length).toBeGreaterThanOrEqual(4);
    for (const [file, raw] of sources) {
      const code = String(raw);
      expect(
        /\b(interval|interval_at|sleep|sleep_until|timeout|timeout_at)\s*\(|Instant::now|\bloop\s*\{/.test(
          code,
        ),
        `${file} keeps a clock`,
      ).toBe(false);
    }
  });

  it("no module that reads the mirrors arms a clock", () => {
    const sources = Object.fromEntries(
      Object.entries(frontend)
        .map(([key, raw]) => [repoPath(key), String(raw)] as const)
        .filter(([file]) => !file.startsWith("src/test/")),
    );
    expect(audit(sources).findings).toEqual([]);
  });

  describe("the audit itself", () => {
    const wrapper =
      'import { invoke } from "@tauri-apps/api/core";\nexport function listRunMirrors(): Promise<unknown[]> {\n  return invoke("code_run_mirrors_list");\n}\n';

    it("lets a plain wrapper and a screen that waits on the sync event through", () => {
      const result = audit({
        "src/lib/code-run-mirrors.ts": wrapper,
        "src/components/mobile/screens/code/Runs.tsx":
          'import { listRunMirrors } from "../../../../lib/code-run-mirrors";\nimport { ACCOUNT_SYNC_UPDATED_EVENT } from "../../../../lib/account-sync-events";\nexport function Runs() {\n  listen(ACCOUNT_SYNC_UPDATED_EVENT, () => listRunMirrors());\n}\n',
      });
      expect(result.readers).toEqual([
        "src/components/mobile/screens/code/Runs.tsx",
        "src/lib/code-run-mirrors.ts",
      ]);
      expect(result.findings).toEqual([]);
    });

    it("finds a screen that polls through the wrapper", () => {
      const result = audit({
        "src/lib/code-run-mirrors.ts": `${wrapper}// Re-read on subrosa://sync-updated\n`,
        "src/components/mobile/screens/code/RunsPoller.tsx":
          'import { listRunMirrors } from "../../../../lib/code-run-mirrors";\nexport function Poller() {\n  setInterval(() => listRunMirrors().then(setRuns), 2000);\n}\n',
      });
      expect(result.findings.map((f) => f.file)).toEqual([
        "src/components/mobile/screens/code/RunsPoller.tsx",
      ]);
    });

    it("finds a hook between the screen and the wrapper", () => {
      const result = audit({
        "src/lib/code-run-mirrors.ts": wrapper,
        "src/lib/use-runs.ts":
          'import { listRunMirrors as load } from "./code-run-mirrors";\nexport function useRuns() {\n  return load();\n}\n',
        "src/components/Screen.tsx":
          'import { useRuns } from "../lib/use-runs";\nexport function Screen() {\n  const t = window["set" + "Timeout"];\n  useRuns();\n}\n',
      });
      expect(result.findings.map((f) => f.file)).toEqual(["src/components/Screen.tsx"]);
    });

    it("finds a loop hidden behind a computed timer in the wrapper", () => {
      const result = audit({
        "src/lib/code-run-mirrors-2.ts":
          'export async function follow() {\n  for (;;) {\n    await invoke("code_run_mirrors_list");\n    await new Promise((r) => globalThis["set" + "Timeout"](r, 3000));\n  }\n}\n// subrosa://sync-updated\n',
      });
      expect(result.findings).toHaveLength(1);
    });

    it("in a shared wrapper module, judges only the statements that read the mirrors", () => {
      const tauri =
        'export function debounce(f: () => void) {\n  return () => setTimeout(f, 300);\n}\nexport function listRunMirrors() {\n  return invoke("code_run_mirrors_list");\n}\n';
      expect(audit({ "src/lib/tauri.ts": tauri }).findings).toEqual([]);
      const polling = `${tauri}export function pollRunMirrors() {\n  setInterval(() => listRunMirrors(), 1000);\n}\n`;
      expect(audit({ "src/lib/tauri.ts": polling }).findings.map((f) => f.reason)).toEqual([
        "pollRunMirrors arms a clock",
      ]);
    });

    it("is not fooled by a comment naming the command", () => {
      expect(
        audit({ "src/lib/x.ts": "// code_run_mirrors_list\nsetInterval(() => 1, 5);\n" }).readers,
      ).toEqual([]);
    });
  });
});
