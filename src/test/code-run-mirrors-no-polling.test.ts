import { describe, expect, it } from "vitest";

// A run mirror reaches the phone by the account's long wait, never by a
// clock (ADR-0130, ADR-0109, ADR-0018). Two rules, both enforced here:
//
// 1. The Rust mirror holds no timer.
// 2. A module that reads the mirrors (the one that calls the command, and
//    every module that reaches it through an import, a re-export, an
//    `export *` or a dynamic `import()`, whatever extension the specifier
//    carries) arms no clock, and imports only from other readers or from a
//    closed list of modules that hold none. A screen that wants a clock has
//    to ask for this list to grow, in review.
//
// Sources are read through Vite (import.meta.glob), never node:fs: the test
// tsconfig has no @types/node.
const frontend = import.meta.glob("../**/*.{ts,tsx}", {
  query: "?raw",
  import: "default",
  eager: true,
});
const rust = import.meta.glob("../../src-tauri/src/code/{mirror.rs,mirror/*.rs,approvals/mod.rs}", {
  query: "?raw",
  import: "default",
  eager: true,
});

const COMMAND = "code_run_mirrors_list";
/// The phone's other reads of a supervised run (lot C6.2): its approval
/// requests and the account's approval keys. A module that reads them is a
/// reader like one that reads the mirrors, held to the same closed list.
const COMMANDS = [COMMAND, "code_approval_requests_list", "code_approval_keys_list"];
const reads = (text: string) => COMMANDS.some((command) => text.includes(command));

/// What a module that reads the mirrors may import besides another reader.
const CLOSED_PACKAGES = new Set(["react", "@tauri-apps/api/core", "@tauri-apps/api/event"]);
const CLOSED_MODULES = new Set([
  "src/lib/tauri.ts",
  "src/lib/i18n.ts",
  "src/lib/account-sync-events.ts",
]);

/// Modules that also hold other things; in them only the statements that
/// touch the mirrors are judged, and their imports are not.
const SHARED_WRAPPERS = new Set(["src/lib/tauri.ts"]);

/// A clock or a loop, however spelled. Each alternative has its own case in
/// "the audit itself".
const CLOCK_PATTERNS = [
  /\bsetInterval\b/,
  /\bsetTimeout\b/,
  /\bsetImmediate\b/,
  /\brequestAnimationFrame\b/,
  /\brequestIdleCallback\b/,
  /\bscheduler\s*\./,
  /\b(globalThis|window|self)\s*\[/,
  /\bfor\s*\(\s*;\s*;\s*\)/,
  /\bwhile\s*\(\s*(true|1)\s*\)/,
];
const hasClock = (code: string) => CLOCK_PATTERNS.some((pattern) => pattern.test(code));

function stripComments(code: string) {
  return code.replace(/\/\*[\s\S]*?\*\//g, "").replace(/(^|[^:"'`])\/\/.*$/gm, "$1");
}

function repoPath(key: string) {
  if (key.startsWith("../../")) return key.slice("../../".length);
  if (key.startsWith("./")) return `src/test/${key.slice("./".length)}`;
  return `src/${key.slice("../".length)}`;
}

/// The module a relative specifier names, an extension given or not
/// (`./a`, `./a.js`, `./a.ts`, `./a/index`).
function resolve(from: string, spec: string, files: Set<string>) {
  if (!spec.startsWith(".")) return undefined;
  const parts = from.split("/").slice(0, -1);
  for (const piece of spec.split("/")) {
    if (piece === "..") parts.pop();
    else if (piece !== ".") parts.push(piece);
  }
  const base = parts.join("/").replace(/\.(m?jsx?|tsx?)$/, "");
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

type Edge = { spec: string; clause: string; kind: "import" | "reexport" | "star" | "dynamic" };

/// Every way a module reaches another.
function edges(code: string): Edge[] {
  const found: Edge[] = [];
  for (const m of code.matchAll(/\bimport\s+(?:type\s+)?([\s\S]*?)\s+from\s+["']([^"']+)["']/g)) {
    found.push({ spec: m[2], clause: m[1], kind: "import" });
  }
  for (const m of code.matchAll(/\bimport\s+["']([^"']+)["']/g)) {
    found.push({ spec: m[1], clause: "", kind: "import" });
  }
  for (const m of code.matchAll(
    /\bexport\s+(?:type\s+)?\{([\s\S]*?)\}\s*from\s+["']([^"']+)["']/g,
  )) {
    found.push({ spec: m[2], clause: m[1], kind: "reexport" });
  }
  for (const m of code.matchAll(/\bexport\s+\*(?:\s+as\s+[\w$]+)?\s+from\s+["']([^"']+)["']/g)) {
    found.push({ spec: m[1], clause: "", kind: "star" });
  }
  for (const m of code.matchAll(/\bimport\s*\(\s*["'`]([^"'`]+)["'`]\s*\)/g)) {
    found.push({ spec: m[1], clause: "", kind: "dynamic" });
  }
  return found;
}

/// Top-level statements, cut at each line that starts a declaration.
function statements(code: string) {
  return code.split(
    /\n(?=(?:export\s+)?(?:default\s+)?(?:async\s+)?(?:function|const|let|class)\b)/,
  );
}

function declared(statement: string) {
  const m = statement.match(
    /^(?:export\s+)?(?:default\s+)?(?:async\s+)?(?:function\s*\*?|const|let|class)\s+([A-Za-z_$][\w$]*)/,
  );
  return m?.[1];
}

const mentions = (text: string, name: string) =>
  new RegExp(`(^|[^\\w$])${name.replace(/\$/g, "\\$")}([^\\w$]|$)`).test(text);

type Finding = { file: string; reason: string };

/// Every module that reads the mirrors, and what is wrong with each.
function audit(sources: Record<string, string>): { readers: string[]; findings: Finding[] } {
  const files = new Set(Object.keys(sources));
  const code = Object.fromEntries(Object.entries(sources).map(([f, s]) => [f, stripComments(s)]));
  // The names through which each reader reaches the mirrors; a module read
  // as a whole (a namespace or a dynamic import) reaches them all.
  const touching = new Map<string, Set<string>>();
  for (const [file, text] of Object.entries(code)) {
    if (reads(text)) touching.set(file, new Set());
  }
  let grew = true;
  while (grew) {
    grew = false;
    for (const [file, text] of Object.entries(code)) {
      const local = new Set<string>();
      let whole = reads(text);
      const exported = new Set<string>();
      for (const edge of edges(text)) {
        const target = resolve(file, edge.spec, files);
        const names = target ? touching.get(target) : undefined;
        if (!target || !names) continue;
        if (edge.kind === "dynamic") {
          whole = true;
          continue;
        }
        if (edge.kind === "star" || /\*\s+as\s+/.test(edge.clause)) {
          whole = true;
          for (const name of names) exported.add(name);
          const alias = edge.clause.match(/\*\s+as\s+([\w$]+)/);
          if (alias) local.add(alias[1]);
          continue;
        }
        const clause = edge.clause.replace(/[{}]/g, " ");
        for (const part of clause.split(",")) {
          const [name, alias] = part
            .trim()
            .replace(/^type\s+/, "")
            .split(/\s+as\s+/)
            .map((s) => s.trim());
          if (!name) continue;
          if (names.has(name) || names.size === 0 || name === "default") {
            if (edge.kind === "reexport") exported.add(alias ?? name);
            else local.add(alias ?? name);
          }
        }
      }
      if (!whole && local.size === 0 && exported.size === 0) continue;
      const own = touching.get(file) ?? new Set<string>();
      const before = own.size;
      const known = !touching.has(file);
      for (const name of exported) own.add(name);
      for (const statement of statements(text)) {
        const name = declared(statement);
        if (!name) continue;
        const touches =
          reads(statement) ||
          /\bimport\s*\(/.test(statement) ||
          [...local].some((n) => mentions(statement, n)) ||
          [...own].some((n) => n !== name && mentions(statement, n));
        if (touches) own.add(name);
      }
      if (known || own.size > before) {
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
        if (name && touching.get(file)?.has(name) && hasClock(statement)) {
          findings.push({ file, reason: `${name} arms a clock` });
        }
      }
      continue;
    }
    if (hasClock(text)) {
      findings.push({ file, reason: "a module that reads the mirrors arms a clock or loops" });
    }
    for (const edge of edges(text)) {
      if (!edge.spec.startsWith(".")) {
        if (!CLOSED_PACKAGES.has(edge.spec)) {
          findings.push({ file, reason: `imports ${edge.spec}, outside the closed list` });
        }
        continue;
      }
      const target = resolve(file, edge.spec, files);
      if (target && touching.has(target)) continue;
      if (!target || !CLOSED_MODULES.has(target) || hasClock(code[target] ?? "")) {
        findings.push({ file, reason: `imports ${edge.spec}, outside the closed list` });
      }
    }
  }
  return { readers: [...touching.keys()].sort(), findings };
}

const repository = () =>
  Object.fromEntries(
    Object.entries(frontend)
      .map(([key, raw]) => [repoPath(key), String(raw)] as const)
      .filter(([file]) => !file.startsWith("src/test/")),
  );

describe("run mirrors are waited for, never polled", () => {
  it("the Rust mirror keeps no clock", () => {
    const sources = Object.entries(rust);
    expect(sources.length).toBeGreaterThanOrEqual(4);
    for (const [file, raw] of sources) {
      expect(
        /\b(interval|interval_at|sleep|sleep_until|timeout|timeout_at)\s*\(|Instant::now|\bloop\s*\{/.test(
          String(raw),
        ),
        `${file} keeps a clock`,
      ).toBe(false);
    }
  });

  it("no module that reads the mirrors arms a clock or imports out of the closed list", () => {
    expect(audit(repository()).findings).toEqual([]);
  });

  it("the closed list holds no clock", () => {
    const sources = repository();
    for (const file of CLOSED_MODULES) {
      expect(sources[file], file).toBeDefined();
      expect(hasClock(stripComments(sources[file])), file).toBe(false);
    }
  });

  describe("the audit itself", () => {
    const wrapper =
      'import { invoke } from "@tauri-apps/api/core";\nexport function listRunMirrors(): Promise<unknown[]> {\n  return invoke("code_run_mirrors_list");\n}\n';
    const screens = "src/components/mobile/screens/code";

    it("lets a plain wrapper and a screen that waits on the sync event through", () => {
      const result = audit({
        "src/lib/code/run-mirrors.ts": wrapper,
        "src/lib/account-sync-events.ts":
          'export const ACCOUNT_SYNC_UPDATED_EVENT = "subrosa://sync-updated";\n',
        [`${screens}/Runs.tsx`]:
          'import { useEffect } from "react";\nimport { listRunMirrors } from "../../../../lib/code/run-mirrors";\nimport { ACCOUNT_SYNC_UPDATED_EVENT } from "../../../../lib/account-sync-events";\nexport function Runs() {\n  useEffect(() => { listen(ACCOUNT_SYNC_UPDATED_EVENT, () => listRunMirrors()); }, []);\n}\n',
      });
      expect(result.readers).toEqual([`${screens}/Runs.tsx`, "src/lib/code/run-mirrors.ts"]);
      expect(result.findings).toEqual([]);
    });

    // The four forms of the audit's second pass, as it wrote them.
    const polls = (file: string, body: string) => ({
      "src/lib/code/run-mirrors.ts": wrapper,
      "src/lib/code/index.ts": 'export { listRunMirrors } from "./run-mirrors";\n',
      "src/lib/studio/workflow/transient.ts": String(
        frontend["../lib/studio/workflow/transient.ts"] ??
          "export function wait(ms: number) {\n  return new Promise((r) => setTimeout(r, ms));\n}\n",
      ),
      [`${screens}/${file}`]: body,
    });
    const caught = (sources: Record<string, string>, file: string) =>
      audit(sources).findings.some((f) => f.file === `${screens}/${file}`);

    it("finds a screen that polls the approval requests", () => {
      const file = "AuditApprovals.tsx";
      const result = audit({
        "src/lib/code/approvals.ts":
          'import { invoke } from "@tauri-apps/api/core";\nexport function listApprovals() {\n  return invoke("code_approval_requests_list");\n}\n',
        [`${screens}/${file}`]:
          'import { listApprovals } from "../../../../lib/code/approvals";\nexport function AuditApprovals() {\n  setInterval(() => void listApprovals(), 2000);\n  return null;\n}\n',
      });
      expect(result.findings.some((f) => f.file === `${screens}/${file}`)).toBe(true);
    });

    it("finds a screen that polls through a re-export", () => {
      const file = "AuditBarrel.tsx";
      expect(
        caught(
          polls(
            file,
            'import { listRunMirrors } from "../../../../lib/code";\nexport function AuditBarrel() {\n  setInterval(() => void listRunMirrors(), 2000);\n  return null;\n}\n',
          ),
          file,
        ),
      ).toBe(true);
    });

    it("finds a screen that polls through export *", () => {
      const sources = polls(
        "AuditStar.tsx",
        'import { listRunMirrors } from "../../../../lib/code";\nexport function AuditStar() {\n  setInterval(() => void listRunMirrors(), 2000);\n}\n',
      );
      sources["src/lib/code/index.ts"] = 'export * from "./run-mirrors";\n';
      expect(caught(sources, "AuditStar.tsx")).toBe(true);
    });

    it("finds a screen that waits with the repository's own wait()", () => {
      const file = "AuditWait.tsx";
      const result = audit(
        polls(
          file,
          'import { wait } from "../../../../lib/studio/workflow/transient";\nimport { listRunMirrors } from "../../../../lib/code/run-mirrors";\nexport async function followRuns(alive: () => boolean, show: (r: unknown[]) => void) {\n  while (alive()) {\n    show(await listRunMirrors());\n    await wait(2000);\n  }\n}\n',
        ),
      );
      expect(result.findings).toContainEqual({
        file: `${screens}/${file}`,
        reason: "imports ../../../../lib/studio/workflow/transient, outside the closed list",
      });
    });

    it("finds a screen that reaches the mirrors through a dynamic import", () => {
      const file = "AuditDynamic.tsx";
      expect(
        caught(
          polls(
            file,
            'export function AuditDynamic() {\n  setInterval(async () => {\n    const m = await import("../../../../lib/code/run-mirrors");\n    await m.listRunMirrors();\n  }, 2000);\n  return null;\n}\n',
          ),
          file,
        ),
      ).toBe(true);
    });

    it("finds a screen that names the wrapper with a .js extension", () => {
      const file = "AuditJsExt.tsx";
      expect(
        caught(
          polls(
            file,
            'import { listRunMirrors } from "../../../../lib/code/run-mirrors.js";\nexport function AuditJsExt() {\n  setInterval(() => void listRunMirrors(), 2000);\n  return null;\n}\n',
          ),
          file,
        ),
      ).toBe(true);
    });

    it("finds a hook between the screen and the wrapper", () => {
      const result = audit({
        "src/lib/code/run-mirrors.ts": wrapper,
        "src/lib/use-runs.ts":
          'import { listRunMirrors as load } from "./code/run-mirrors";\nexport function useRuns() {\n  return load();\n}\n',
        "src/components/Screen.tsx":
          'import { useRuns } from "../lib/use-runs";\nexport function Screen() {\n  useRuns();\n  requestAnimationFrame(() => useRuns());\n}\n',
      });
      expect(result.findings.map((f) => f.file)).toEqual(["src/components/Screen.tsx"]);
    });

    // One case per alternative of the clock, alone (the audit's MB5).
    it.each([
      ["setInterval", "setInterval(() => listRunMirrors(), 1000);"],
      ["setTimeout", "setTimeout(() => listRunMirrors(), 1000);"],
      ["setImmediate", "setImmediate(() => listRunMirrors());"],
      ["requestAnimationFrame", "requestAnimationFrame(() => listRunMirrors());"],
      ["requestIdleCallback", "requestIdleCallback(() => listRunMirrors());"],
      ["scheduler", "scheduler.postTask(() => listRunMirrors());"],
      ["computed timer", 'globalThis["set" + "Timeout"](() => listRunMirrors(), 1);'],
      ["for (;;)", "async function f() { for (;;) { await listRunMirrors(); } }"],
      ["while (true)", "async function f() { while (true) { await listRunMirrors(); } }"],
      ["while (1)", "async function f() { while (1) { await listRunMirrors(); } }"],
    ])("finds %s", (_label, line) => {
      const result = audit({
        "src/lib/code/run-mirrors.ts": wrapper,
        [`${screens}/Clock.tsx`]: `import { listRunMirrors } from "../../../../lib/code/run-mirrors";\nexport function Clock() {\n  ${line}\n}\n`,
      });
      expect(result.findings.map((f) => f.reason)).toEqual([
        "a module that reads the mirrors arms a clock or loops",
      ]);
    });

    it("refuses a package outside the closed list", () => {
      const result = audit({
        "src/lib/code/run-mirrors.ts": wrapper,
        [`${screens}/Lib.tsx`]:
          'import { listRunMirrors } from "../../../../lib/code/run-mirrors";\nimport { interval } from "rxjs";\nexport function Lib() {\n  interval(1000).subscribe(() => listRunMirrors());\n}\n',
      });
      expect(result.findings.map((f) => f.reason)).toEqual([
        "imports rxjs, outside the closed list",
      ]);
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
