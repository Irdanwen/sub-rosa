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
const rust = import.meta.glob(
  "../../src-tauri/src/code/{mirror.rs,mirror/*.rs,approvals/mod.rs,phone/mod.rs,phone/notice.rs}",
  {
    query: "?raw",
    import: "default",
    eager: true,
  },
);

const COMMAND = "code_run_mirrors_list";
/// The phone's other reads of a supervised run (lot C6.2): its approval
/// requests and the account's approval keys. A module that reads them is a
/// reader like one that reads the mirrors, held to the same closed list.
/// Lot C6.3 adds the turns a phone sent to a run.
const COMMANDS = [
  COMMAND,
  "code_approval_requests_list",
  "code_approval_keys_list",
  "code_phone_turns_list",
];
const reads = (text: string) => COMMANDS.some((command) => text.includes(command));

/// What a module that reads the mirrors may import besides another reader.
/// Lot C6.3 adds the icons its modules draw (an icon module is a drawing
/// and arms nothing): the dictation button's, and the two the stack header
/// and the empty state import.
const CLOSED_PACKAGES = new Set([
  "react",
  "@tauri-apps/api/core",
  "@tauri-apps/api/event",
  "central-icons/IconMicrophone",
  "central-icons/IconChevronLeftMedium",
  "central-icons/IconExclamationCircle",
  // Lot X2, second pass: the icon of the Code space's name, drawn by the one
  // component the desktop's sidebar and the phone's runs screen share.
  "central-icons/IconCode",
]);
/// Lot C6.3 adds three modules its screens need: the error wording, the
/// stack header and the shared empty state. Pass 2 of C6.3 (M5): a closed
/// module is SEALED, transitively: it re-exports nothing, and imports only
/// types, JSON, closed packages and other closed modules ("every closed
/// module is sealed"), so no clock is reached through it.
/// `account-sync-events` left the list then: it imports far past it (the
/// readers listen to `subrosa://sync-updated` themselves).
/// L132 adds the keyboard hook the key screen's confirmation takes its focus
/// from (spec modal-focus): it imports `react` only, and arms no timer.
const CLOSED_MODULES = new Set([
  "src/lib/tauri.ts",
  "src/lib/i18n.ts",
  "src/lib/errors.ts",
  "src/lib/modal-focus.ts",
  "src/components/mobile/StackHeader.tsx",
  "src/components/ui/EmptyState.tsx",
  // Lot X2, second pass: an icon and one sentence, no state, no effect, no
  // import but the icon, the sentence's catalog and React's own types.
  "src/components/code/CodeSpaceMark.tsx",
  // Lot C7.6: the team's queue on the phone, read only. Both are sealed: the
  // digest module imports the language module and JSON alone, and the screen
  // imports the digest module and the language module.
  "src/lib/code/team-digest.ts",
  "src/components/mobile/screens/code/TeamPhone.tsx",
]);

/// The shells that mount a reader without reading anything themselves (lot
/// C6.3): a closed, exact list of (shell, module, component). A shell is not
/// a reader for importing that one component from that one module, as long
/// as it only renders it: every mention a self-closing JSX element with
/// plain props, never a `key`; and (pass 2 of C6.3, M5) the element stands
/// in exactly the statement written here, whitespace and comments apart (so
/// no clock can make it blink, and no ancestor is added around it), while
/// every `key` of the shell is one of the exact list below (so no clock can
/// key an ancestor to remount it). Anything else makes the shell a reader,
/// judged like any other.
type ShellMount = {
  from: string;
  name: string;
  statement: string;
  keys: string[];
  /// Pass 3 of C6.3 (M3): where the shell renders what it mounted, exactly
  /// once, so the rendering cannot blink or gain an ancestor either.
  frame?: { text: string; variable: string };
};
const SHELL_MOUNTS: Record<string, ShellMount> = {
  "src/app/mobile/MobileApp.tsx": {
    from: "src/components/mobile/screens/code/CodeRoute.tsx",
    name: "CodeRoute",
    statement:
      '} else if (top?.view === "code-runs" || top?.view === "code-run" || top?.view === "code-keys") { screen = ( <CodeRoute route={top} onBack={nav.pop} onOpen={nav.push} speak={speakAloud} biometric={keyAsksFaceId} /> ); } else if',
    keys: ["shown", "top.noteId", `\`chat-\${agentChatEpoch}\``, `\`\${nav.tab}:\${nav.depth}\``],
    frame: {
      text: `<div className="mobile-screen" data-nav={navMotion} key={\`\${nav.tab}:\${nav.depth}\`} ref={screenRef} onTouchStart={onShellTouchStart} onTouchMove={onShellTouchMove} onTouchEnd={onShellTouchEnd} onTouchCancel={onShellTouchEnd} > {screen} </div>`,
      variable: "screen",
    },
  },
  "src/components/settings/AccountSettingsSection.tsx": {
    from: "src/components/settings/CodeApprovalKeysCard.tsx",
    name: "CodeApprovalKeysCard",
    statement:
      "</AccountCard> {} {isMobilePlatform() ? null : <CodeApprovalKeysCard />} <AccountCard title=",
    keys: [`\`\${issue.lane}:\${issue.item_id}\``, "item.object_id", "device.id"],
  },
};

const flat = (code: string) => code.replace(/\s+/g, " ");

/// Every `key` expression a module gives an element.
function keysOf(code: string) {
  return [...flat(code).matchAll(/\bkey=\{((?:[^{}]|\{[^{}]*\})*)\}/g)].map((m) => m[1]);
}

/// Whether `code` only renders `name`: every mention of it, the import
/// apart, is a self-closing JSX element whose props are each a plain name
/// or member (`route={top}`, `onBack={nav.pop}`): no call, no arrow, no
/// spread, and never a `key`, so nothing in the element can remount it.
function onlyMounts(code: string, name: string) {
  const importing = new RegExp(
    `\\bimport\\s*\\{[^}]*\\b${name}\\b[^}]*\\}\\s*from\\s*["'][^"']+["'];?`,
    "g",
  );
  const imports = code.match(importing)?.length ?? 0;
  const rest = code.replace(importing, "");
  const mentions = rest.match(new RegExp(`(^|[^\\w$])${name}(?![\\w$])`, "g"))?.length ?? 0;
  const opened = rest.match(new RegExp(`<${name}(?![\\w$])`, "g"))?.length ?? 0;
  const plain =
    rest.match(
      new RegExp(
        `<${name}(?:\\s+(?!key\\s*=)[A-Za-z]+=\\{[A-Za-z_$][\\w$]*(?:\\.[A-Za-z_$][\\w$]*)*\\})*\\s*\\/>`,
        "g",
      ),
    )?.length ?? 0;
  return imports === 1 && opened >= 1 && plain === opened && mentions === opened;
}

function mounted(file: string, target: string | undefined, name: string, code: string) {
  const mount = SHELL_MOUNTS[file];
  if (!mount || target !== mount.from || name !== mount.name || !onlyMounts(code, name)) {
    return false;
  }
  const text = flat(code);
  const once = text.split(mount.statement).length === 2;
  const framed =
    !mount.frame ||
    (text.split(mount.frame.text).length === 2 &&
      text.split(`{${mount.frame.variable}}`).length === 2);
  return once && framed && keysOf(code).every((key) => mount.keys.includes(key));
}

/// Modules that also hold other things; in them only the statements that
/// touch the mirrors are judged, and their imports are not. A reader that
/// imports another name from one (pass 2 of C6.3, M5) gets it only if the
/// module declares it itself (no re-export), its statement arms no clock,
/// and it names nothing the module imports from outside the closed list.
const SHARED_WRAPPERS = new Set(["src/lib/tauri.ts"]);

/// A loop in a reader, however it ends (pass 2 of C6.3, M5: `while
/// (alive())` around an awaited wait is a poll). Judged in readers only.
const READER_LOOPS = [/\bwhile\s*\(/, /\bdo\s*\{/, /\bfor\s*\([^;)]*;[^;)]*;[^)]*\)/];

/// A clock or a loop, however spelled. Each alternative has its own case in
/// "the audit itself".
const CLOCK_PATTERNS = [
  /\bAbortSignal\s*\.\s*timeout\b/,
  /\bqueueMicrotask\b/,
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

/// Whether a closed module is sealed, transitively: no clock, no
/// re-export, no bare or dynamic import, and every import a type, JSON, a
/// closed package or another closed module that is sealed too (pass 2 of
/// C6.3, M5). The reason it is not, or null.
function unsealed(
  file: string,
  code: Record<string, string>,
  files: Set<string>,
  seen = new Set<string>(),
): string | null {
  if (seen.has(file)) return null;
  seen.add(file);
  const text = code[file];
  if (text === undefined) return `${file} is missing`;
  if (hasClock(text)) return `${file} arms a clock`;
  if (/\bexport\s+(?:type\s+)?\{[^}]*\}\s*from\b|\bexport\s+\*/.test(text)) {
    return `${file} re-exports`;
  }
  if (/\bimport\s*\(/.test(text) || /\bimport\s+["']/.test(text)) {
    return `${file} imports a module for its effects or at run time`;
  }
  for (const m of text.matchAll(/\bimport\s+(type\s+)?([\s\S]*?)\s+from\s+["']([^"']+)["']/g)) {
    const clause = m[2].trim();
    const typeOnly = Boolean(m[1]) || /^\{\s*(?:type\s+[\w$]+\s*(?:,\s*)?)+\}$/.test(clause);
    const spec = m[3];
    if (typeOnly || spec.endsWith(".json")) continue;
    if (!spec.startsWith(".")) {
      if (!CLOSED_PACKAGES.has(spec)) return `${file} imports ${spec}`;
      continue;
    }
    const target = resolve(file, spec, files);
    if (!target || !CLOSED_MODULES.has(target) || SHARED_WRAPPERS.has(target)) {
      return `${file} imports ${spec}`;
    }
    const deeper = unsealed(target, code, files, seen);
    if (deeper) return deeper;
  }
  return null;
}

/// The value names a module imports from outside the closed list.
function foreignNames(file: string, text: string, files: Set<string>) {
  const names = new Set<string>();
  for (const m of text.matchAll(/\bimport\s+(type\s+)?([\s\S]*?)\s+from\s+["']([^"']+)["']/g)) {
    if (m[1]) continue;
    const spec = m[3];
    const target = spec.startsWith(".") ? resolve(file, spec, files) : undefined;
    const closed = spec.startsWith(".")
      ? Boolean(target && CLOSED_MODULES.has(target))
      : CLOSED_PACKAGES.has(spec);
    if (closed) continue;
    for (const part of m[2].replace(/[{}]/g, " ").split(",")) {
      const piece = part.trim();
      if (!piece || piece.startsWith("type ")) continue;
      const local = piece
        .split(/\s+as\s+/)
        .pop()
        ?.trim();
      if (local) names.add(local);
    }
  }
  return names;
}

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
          if (edge.kind === "import" && !alias && mounted(file, target, name, text)) continue;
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
    } else if (READER_LOOPS.some((pattern) => pattern.test(text))) {
      findings.push({ file, reason: "a module that reads the mirrors loops" });
    }
    // Pass 3 of C6.3 (M3): a reader that calls itself polls without a clock.
    for (const statement of statements(text)) {
      const name = declared(statement);
      const body = name ? statement.slice(statement.indexOf(name) + name.length) : "";
      if (name && mentions(body, name)) {
        findings.push({ file, reason: `${name} calls itself` });
      }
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
        continue;
      }
      if (SHARED_WRAPPERS.has(target)) {
        // Only what the wrapper declares itself, clock-free, and built on
        // nothing it imports from outside the closed list.
        const foreign = foreignNames(target, code[target], files);
        for (const part of edge.clause.replace(/[{}]/g, " ").split(",")) {
          const name = part
            .trim()
            .replace(/^type\s+/, "")
            .split(/\s+as\s+/)[0]
            ?.trim();
          if (!name || part.trim().startsWith("type ")) continue;
          const statement = statements(code[target]).find((st) => declared(st) === name);
          if (
            !statement ||
            hasClock(statement) ||
            [...foreign].some((other) => mentions(statement, other))
          ) {
            findings.push({
              file,
              reason: `imports ${name} from ${edge.spec}, outside the closed list`,
            });
          }
        }
        continue;
      }
      const reason = unsealed(target, code, files);
      if (reason) {
        findings.push({
          file,
          reason: `imports ${edge.spec}, a closed module not sealed (${reason})`,
        });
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

  it("the phone's screens are readers, and their shells are not (lot C6.3)", () => {
    const { readers } = audit(repository());
    for (const file of [
      "src/lib/code/supervision.ts",
      "src/components/mobile/screens/code/CodeRoute.tsx",
      "src/components/mobile/screens/code/CodeRunsScreen.tsx",
      "src/components/mobile/screens/code/CodeRunScreen.tsx",
      "src/components/mobile/screens/code/CodeKeysScreen.tsx",
      "src/components/settings/CodeApprovalKeysCard.tsx",
    ]) {
      expect(readers, file).toContain(file);
    }
    for (const shell of Object.keys(SHELL_MOUNTS)) {
      expect(readers, shell).not.toContain(shell);
    }
  });

  it("every closed module is sealed, transitively (pass 2 of C6.3)", () => {
    const sources = repository();
    const code = Object.fromEntries(Object.entries(sources).map(([f, t]) => [f, stripComments(t)]));
    const files = new Set(Object.keys(sources));
    for (const file of CLOSED_MODULES) {
      if (SHARED_WRAPPERS.has(file)) continue;
      expect(unsealed(file, code, files), file).toBeNull();
    }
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
        [`${screens}/Runs.tsx`]:
          'import { useEffect } from "react";\nimport { listen } from "@tauri-apps/api/event";\nimport { listRunMirrors } from "../../../../lib/code/run-mirrors";\nexport function Runs() {\n  useEffect(() => { listen("subrosa://sync-updated", () => listRunMirrors()); }, []);\n}\n',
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

    // Lot C6.3: the shells that mount a reader, a closed and exact list.
    describe("a shell that mounts a reader", () => {
      const route =
        'import { listRunMirrors } from "../../../../lib/code/run-mirrors";\nexport function CodeRoute() {\n  listRunMirrors();\n  return null;\n}\n';
      const MOUNT =
        "<CodeRoute route={top} onBack={nav.pop} onOpen={nav.push} speak={speakAloud} biometric={keyAsksFaceId} />";
      /// A shell as MobileApp is written: a clock of its own, the routes in
      /// an if-else chain, the screen inside the keyed screen frame.
      const shell = (
        mount = `screen = (\n      ${MOUNT}\n    );`,
        extra = "",
      ): Record<string, string> => ({
        "src/lib/code/run-mirrors.ts": wrapper,
        "src/components/mobile/screens/code/CodeRoute.tsx": route,
        "src/app/mobile/MobileApp.tsx": `import { CodeRoute } from "../../components/mobile/screens/code/CodeRoute";\nexport function MobileApp() {\n  setTimeout(() => 1, 5);\n  let screen = null;\n  ${extra}\n  if (top?.view === "today") {\n    screen = null;\n  } else if (top?.view === "code-runs" || top?.view === "code-run" || top?.view === "code-keys") {\n    // Fork (lot C6.3): mounted, never called.\n    ${mount}\n  } else if (top) {\n    screen = null;\n  }\n  return (${FRAME});\n}\n`,
      });
      const FRAME = SHELL_MOUNTS["src/app/mobile/MobileApp.tsx"].frame?.text ?? "";
      const shellIsReader = (sources: Record<string, string>) =>
        audit(sources).readers.includes("src/app/mobile/MobileApp.tsx");

      it("is the exact list it says", () => {
        expect(Object.keys(SHELL_MOUNTS)).toEqual([
          "src/app/mobile/MobileApp.tsx",
          "src/components/settings/AccountSettingsSection.tsx",
        ]);
        expect(SHELL_MOUNTS["src/app/mobile/MobileApp.tsx"]).toMatchObject({
          from: "src/components/mobile/screens/code/CodeRoute.tsx",
          name: "CodeRoute",
        });
        expect(SHELL_MOUNTS["src/components/settings/AccountSettingsSection.tsx"]).toMatchObject({
          from: "src/components/settings/CodeApprovalKeysCard.tsx",
          name: "CodeApprovalKeysCard",
        });
      });

      it("is not a reader while it only renders the component, where the list says", () => {
        expect(shellIsReader(shell())).toBe(false);
        expect(audit(shell()).findings).toEqual([]);
      });

      it.each([
        ["calls it", "screen = CodeRoute({});"],
        ["passes it on", "screen = render(CodeRoute);"],
        ["keys it, to remount it", "screen = <CodeRoute key={tick} />;"],
        ["gives it an arrow", "screen = <CodeRoute onBack={() => poll()} />;"],
        ["spreads props into it", "screen = <CodeRoute {...props} />;"],
        ["gives it a call", "screen = <CodeRoute route={next()} />;"],
        // Pass 2 of C6.3 (M5), the auditor's forms: an ancestor keyed on a
        // clock, and a mount that blinks with one.
        ["wraps it in a keyed ancestor", `screen = <div key={pollTick}>${MOUNT}</div>;`],
        ["mounts it on a clock", `screen = pollTick % 2 === 0 ? ${MOUNT} : null;`],
      ])("becomes a reader, judged, when it %s", (_label, mount) => {
        expect(shellIsReader(shell(mount))).toBe(true);
        expect(audit(shell(mount)).findings).toContainEqual({
          file: "src/app/mobile/MobileApp.tsx",
          reason: "a module that reads the mirrors arms a clock or loops",
        });
      });

      // Pass 3 of C6.3 (M3), the counter-check's forms: an ancestor keyed
      // with a name the list allows but bound to a clock, and a render that
      // blinks where the screen is shown.
      it.each([
        ["keys an ancestor with an allowed name", "<div key={shown}>{screen}</div>"],
        ["blinks where the screen is rendered", "{pollTick % 2 === 0 ? screen : null}"],
      ])("becomes a reader when it %s", (_label, render) => {
        const sources = shell();
        sources["src/app/mobile/MobileApp.tsx"] = sources["src/app/mobile/MobileApp.tsx"].replace(
          "{screen}",
          render,
        );
        expect(shellIsReader(sources)).toBe(true);
      });

      it("becomes a reader when any element of it takes a key the list does not name", () => {
        const sources = shell(undefined, "const frame = <div key={pollTick}>{null}</div>;");
        expect(shellIsReader(sources)).toBe(true);
      });

      it("covers no other shell, and no other component of the module", () => {
        const sources = shell();
        sources["src/app/mobile/Other.tsx"] = sources["src/app/mobile/MobileApp.tsx"];
        expect(audit(sources).readers).toContain("src/app/mobile/Other.tsx");
        const other = shell();
        other["src/components/mobile/screens/code/CodeRoute.tsx"] +=
          "export function CodeRunsScreen() {\n  return listRunMirrors();\n}\n";
        other["src/app/mobile/MobileApp.tsx"] = other["src/app/mobile/MobileApp.tsx"]
          .replace("import { CodeRoute }", "import { CodeRunsScreen }")
          .replaceAll("<CodeRoute ", "<CodeRunsScreen ");
        expect(audit(other).readers).toContain("src/app/mobile/MobileApp.tsx");
      });
    });

    // Pass 2 of C6.3 (M5): a closed module is sealed, transitively, and a
    // reader that loops is a reader that polls.
    describe("a closed module, and a loop", () => {
      const header =
        'import { t } from "../../lib/i18n";\nexport function StackHeader() {\n  return t("Back");\n}\n';
      const sources = (stack: string, screen: string): Record<string, string> => ({
        "src/lib/code/run-mirrors.ts": wrapper,
        "src/lib/i18n.ts":
          'import fr from "../locales/fr.json";\nexport function t(s: string) {\n  return s;\n}\n',
        "src/lib/studio/workflow/transient.ts":
          "export function wait(ms: number) {\n  return new Promise((r) => setTimeout(r, ms));\n}\n",
        "src/components/mobile/StackHeader.tsx": stack,
        [`${screens}/Runs.tsx`]: screen,
      });
      const plainScreen =
        'import { StackHeader } from "../../StackHeader";\nimport { listRunMirrors } from "../../../../lib/code/run-mirrors";\nexport function Runs() {\n  listRunMirrors();\n  return StackHeader();\n}\n';

      it("lets a sealed closed module through", () => {
        expect(audit(sources(header, plainScreen)).findings).toEqual([]);
      });

      it("finds a wait re-exported by a closed module and the loop around it", () => {
        const result = audit(
          sources(
            `${header}export { wait } from "../../lib/studio/workflow/transient";\n`,
            'import { StackHeader, wait } from "../../StackHeader";\nimport { listRunMirrors } from "../../../../lib/code/run-mirrors";\nexport async function followRuns(alive: () => boolean, show: (r: unknown) => void) {\n  while (alive()) {\n    show(await listRunMirrors());\n    await wait(2000);\n  }\n}\n',
          ),
        );
        const reasons = result.findings.map((f) => f.reason);
        expect(reasons).toContain("a module that reads the mirrors loops");
        expect(reasons.some((r) => r.includes("not sealed"))).toBe(true);
      });

      it("finds a closed module that imports past the list", () => {
        const result = audit(
          sources(
            `import { wait } from "../../lib/studio/workflow/transient";\n${header}export function later() {\n  return wait(1);\n}\n`,
            plainScreen,
          ),
        );
        expect(result.findings.map((f) => f.reason).some((r) => r.includes("not sealed"))).toBe(
          true,
        );
      });

      it("finds a name a shared wrapper re-exports, or builds on what it imports from outside", () => {
        const tauri =
          'import { invoke } from "@tauri-apps/api/core";\nimport { wait } from "./studio/workflow/transient";\nexport { wait as pause } from "./studio/workflow/transient";\nexport function rest() {\n  return wait(5);\n}\nexport function mobileDictationStart() {\n  return invoke("mobile_dictation_start");\n}\n';
        const base = sources(header, plainScreen);
        base["src/lib/tauri.ts"] = tauri;
        for (const name of ["pause", "rest"]) {
          base[`${screens}/Runs.tsx`] =
            `import { ${name} } from "../../../../lib/tauri";\nimport { listRunMirrors } from "../../../../lib/code/run-mirrors";\nexport function Runs() {\n  listRunMirrors();\n  return ${name};\n}\n`;
          expect(
            audit(base).findings.map((f) => f.reason),
            name,
          ).toContain(`imports ${name} from ../../../../lib/tauri, outside the closed list`);
        }
        base[`${screens}/Runs.tsx`] =
          'import { mobileDictationStart } from "../../../../lib/tauri";\nimport { listRunMirrors } from "../../../../lib/code/run-mirrors";\nexport function Runs() {\n  listRunMirrors();\n  return mobileDictationStart;\n}\n';
        expect(audit(base).findings).toEqual([]);
      });

      it.each([
        [
          "itself, after an AbortSignal timeout",
          'export function followRuns(): Promise<void> {\n  return listRunMirrors().then(() => new Promise<void>((r) => AbortSignal.timeout(2000).addEventListener("abort", () => r()))).then(followRuns);\n}',
        ],
        [
          "itself, with no timer at all",
          "export function followRuns(): Promise<void> {\n  return listRunMirrors().then(() => followRuns());\n}",
        ],
      ])("finds a reader that calls %s", (_label, line) => {
        const result = audit({
          "src/lib/code/run-mirrors.ts": wrapper,
          [`${screens}/Self.tsx`]: `import { listRunMirrors } from "../../../../lib/code/run-mirrors";\n${line}\n`,
        });
        expect(result.findings.map((f) => f.reason)).toContain("followRuns calls itself");
      });

      it.each([
        ["while", "async function f() { while (go()) { await listRunMirrors(); } }"],
        ["do", "async function f() { do { await listRunMirrors(); } while (go()); }"],
        ["for", "async function f() { for (let i = 0; i < 1e9; i++) { await listRunMirrors(); } }"],
      ])("finds a reader that loops with %s", (_label, line) => {
        const result = audit({
          "src/lib/code/run-mirrors.ts": wrapper,
          [`${screens}/Loop.tsx`]: `import { listRunMirrors } from "../../../../lib/code/run-mirrors";\n${line}\n`,
        });
        expect(result.findings.map((f) => f.reason)).toContain(
          "a module that reads the mirrors loops",
        );
      });
    });

    it("is not fooled by a comment naming the command", () => {
      expect(
        audit({ "src/lib/x.ts": "// code_run_mirrors_list\nsetInterval(() => 1, 5);\n" }).readers,
      ).toEqual([]);
    });
  });
});
