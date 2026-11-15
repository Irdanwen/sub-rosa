/**
 * The GitHub workflow Sub Rosa provides for `/sr` comments (lot C5.2,
 * `docs/templates/subrosa-code-on-comment.yml`): who may start it is a
 * closed, exact list; a fork's branch never meets the key; the comment is
 * data, never script; and the template is not one of Sub Rosa's own
 * workflows.
 */

// @ts-expect-error node:fs is available in the Vitest runtime.
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

// Paths from the repository's root, where vitest runs.
const TEMPLATE = "docs/templates/subrosa-code-on-comment.yml";
const source = readFileSync(TEMPLATE, "utf8") as string;
/** The template without its comments: what GitHub reads. */
const yaml = source
  .split("\n")
  .filter((line: string) => !line.trimStart().startsWith("#"))
  .join("\n");

/** A job's block: from `  <name>:` to the next job or the end. */
function job(name: string): string {
  const start = yaml.indexOf(`\n  ${name}:\n`);
  expect(start, `job ${name}`).toBeGreaterThan(-1);
  const rest = yaml.slice(start + 1);
  const next = rest.slice(1).search(/\n {2}[a-z][a-z0-9_-]*:\n/);
  return next < 0 ? rest : rest.slice(0, next + 1);
}

/** Every `run:` script of a block, its lines. */
function scripts(block: string): string[] {
  const out: string[] = [];
  const lines = block.split("\n");
  for (let i = 0; i < lines.length; i++) {
    const match = /^(\s*)run: \|$/.exec(lines[i] ?? "");
    if (!match) continue;
    const indent = (match[1] ?? "").length;
    const body: string[] = [];
    for (i += 1; i < lines.length; i++) {
      const line = lines[i] ?? "";
      if (line.trim() !== "" && line.length - line.trimStart().length <= indent) {
        i -= 1;
        break;
      }
      body.push(line);
    }
    out.push(body.join("\n"));
  }
  return out;
}

const AUTHORS = ["OWNER", "MEMBER", "COLLABORATOR"];

/** A job's steps, by their `name:` (`uses:` steps have none). */
function steps(block: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const step of block.split(/\n {6}- /).slice(1)) {
    const name = /^name: (.+)$/m.exec(step)?.[1];
    if (name) out[name.trim()] = step;
  }
  return out;
}

describe("the /sr workflow template", () => {
  it("starts only for the closed list of authors, on a pull request's comment", () => {
    const gate = job("gate");
    const lists = [...gate.matchAll(/fromJSON\('(\[[^\]]*\])'\)/g)].map((m) => m[1] ?? "");
    expect(lists).toHaveLength(1);
    expect(JSON.parse(lists[0] ?? "[]")).toEqual(AUTHORS);
    expect(gate).toContain("contains(fromJSON(");
    expect(gate).toContain("github.event.comment.author_association)");
    expect(gate).toContain("github.event.issue.pull_request &&");
    // No other association word anywhere GitHub reads.
    for (const other of [
      "CONTRIBUTOR",
      "FIRST_TIME_CONTRIBUTOR",
      "FIRST_TIMER",
      "NONE",
      "MANNEQUIN",
    ]) {
      expect(yaml).not.toContain(`"${other}"`);
    }
    // And GitHub's own word on write access, read again.
    const check = scripts(gate).join("\n");
    expect(check).toContain("collaborators/$AUTHOR/permission\" --jq '.permission'");
    expect(check).toMatch(/case "\$permission" in\s+admin\|write\) ;;\s+\*\)/);
  });

  it("is triggered by comments alone, with no permission by default", () => {
    expect(yaml).toMatch(/\non:\n {2}issue_comment:\n {4}types: \[created\]\n/);
    for (const trigger of ["pull_request_target", "workflow_run", "pull_request:", "push:"]) {
      expect(yaml).not.toContain(trigger);
    }
    expect(yaml).toContain("\npermissions: {}\n");
  });

  it("refuses a fork's branch before any secret", () => {
    const gate = job("gate");
    const run = job("run");
    expect(gate).not.toContain("secrets.");
    expect(scripts(gate).join("\n")).toMatch(
      /head_repo=\$\(jq -r '\.head\.repo\.full_name \/\/ ""'[^\n]*\n\s*if \[ "\$head_repo" != "\$REPO" \]; then\n[^\n]*\n\s*exit 1/,
    );
    expect(run).toContain("needs: gate");
    // biome-ignore lint/suspicious/noTemplateCurlyInString: a GitHub expression, not a template.
    expect(run).toContain("ref: ${{ needs.gate.outputs.head_sha }}");
    expect(run).toContain("persist-credentials: false");
  });

  it("never lets the key reach the agent: a 0600 file, deleted before the run", () => {
    const named = steps(job("run"));
    const withKey = Object.entries(named).filter(([, step]) => step.includes("secrets."));
    expect(withKey.map(([name]) => name)).toEqual([
      "Write the request and hand over the key",
      "Check what goes out",
    ]);
    for (const [, step] of withKey) {
      expect(step).not.toContain("GH_TOKEN");
      expect(step).not.toContain("github.token");
      expect(step).not.toContain("SUBROSA_DEV_API_KEY:");
    }
    const handOver = named["Write the request and hand over the key"] ?? "";
    expect(handOver).toMatch(/umask 077[\s\S]*printf '%s' "\$KEY" > "\$RUNNER_TEMP\/subrosa\/key"/);
    const runStep = named["Run Sub Rosa"] ?? "";
    expect(runStep).not.toContain("secrets.");
    expect(runStep).not.toMatch(/\n\s+SUBROSA_DEV_API_KEY:/);
    const read = runStep.indexOf('key=$(cat "$key_file")');
    const removed = runStep.indexOf('rm -f "$key_file"');
    const started = runStep.indexOf('SUBROSA_DEV_API_KEY="$key" "$BIN" run');
    expect(read).toBeGreaterThan(-1);
    expect(removed).toBeGreaterThan(read);
    expect(started).toBeGreaterThan(removed);
  });

  it("publishes nothing that holds the key, and fails closed", () => {
    const named = steps(job("run"));
    const check = named["Check what goes out"] ?? "";
    expect(check).toContain("if: always()");
    expect(check).toContain('git log -p --format=%B "$HEAD_SHA..HEAD"');
    expect(check).toContain(
      `grep -qF -f <(printf '%s\\n' "$KEY") "$out/outgoing.txt"; then leaked=yes`,
    );
    expect(check).toContain(`grep -qE 'cdm_[A-Za-z0-9]{8,}' "$out/outgoing.txt"; then leaked=yes`);
    expect(check).toMatch(/echo withheld > "\$out\/verdict"\n[^\n]*\n\s*exit 1/);
    const push = named["Push the run's changes"] ?? "";
    expect(push).not.toContain("if:");
    expect(push).toContain('[ "$(cat "$out/verdict")" = clean ]');
    expect(push).toContain('push "https://github.com/$REPO.git" "$scanned:refs/heads/$HEAD_REF"');
    const answer = named["Answer on the pull request"] ?? "";
    expect(answer).toContain('verdict=$(cat "$out/verdict" 2>/dev/null || echo missing)');
    expect(answer).toContain(`grep -qE 'cdm_[A-Za-z0-9]{8,}' "$out/answer.txt"`);
    expect(answer).toMatch(
      /if \[ "\$verdict" = clean \]; then\n\s+printf[^\n]*\n\s+cat "\$out\/answer.txt"/,
    );
    expect(answer).toContain("the answer was withheld: it contained a secret.");
    expect(answer.trimEnd().endsWith('[ "$verdict" = clean ]')).toBe(true);
  });

  it("never puts the comment or a branch name into a script", () => {
    for (const script of scripts(yaml)) {
      expect(script).not.toContain("${{");
    }
    // biome-ignore lint/suspicious/noTemplateCurlyInString: a GitHub expression, not a template.
    expect(yaml).toContain("COMMENT: ${{ github.event.comment.body }}");
  });

  it("pushes no change to .github/ and runs no hook of the repository", () => {
    const check = steps(job("run"))["Check what goes out"] ?? "";
    expect(check).toContain(`git diff --name-only "$HEAD_SHA" HEAD | grep -q '^\\.github/'`);
    expect(check).toContain("core.hooksPath=/dev/null commit --no-verify");
  });

  it("is a template, not one of Sub Rosa's own workflows", () => {
    const workflows = ".github/workflows";
    const own: string[] = existsSync(workflows) ? (readdirSync(workflows) as string[]) : [];
    for (const name of own) {
      expect(readFileSync(`${workflows}/${name}`, "utf8") as string).not.toContain(
        "SUBROSA_CDM_KEY",
      );
    }
  });
});

/** The template's own scripts, run for real on a scratch repository: the
 * gate on what goes out holds back a key, and the answer step posts the
 * fixed sentence instead of what was held back (`gh` is a stub). */
describe("the /sr workflow's gate on what goes out, run", () => {
  // @ts-expect-error node modules are available in the Vitest runtime.
  const { execFileSync, spawnSync } = require("node:child_process");
  // @ts-expect-error node modules are available in the Vitest runtime.
  const { mkdtempSync, writeFileSync, chmodSync, mkdirSync } = require("node:fs");
  // @ts-expect-error node modules are available in the Vitest runtime.
  const { tmpdir } = require("node:os");
  const named = steps(job("run"));
  const scriptOf = (name: string) => scripts(named[name] ?? "")[0] ?? "";
  const check = scriptOf("Check what goes out");
  const answer = scriptOf("Answer on the pull request");
  const KEY = "sr-test-secret-value-42";

  function scratch(answerText: string, fileText: string) {
    const root = mkdtempSync(`${tmpdir()}/sr-workflow-`) as string;
    const repo = `${root}/repo`;
    const temp = `${root}/temp`;
    mkdirSync(`${temp}/subrosa`, { recursive: true });
    mkdirSync(repo);
    const git = (...args: string[]) =>
      execFileSync("git", ["-c", "user.name=T", "-c", "user.email=t@t", ...args], {
        cwd: repo,
        env: { PATH: "/usr/bin:/bin", HOME: root, GIT_CONFIG_NOSYSTEM: "1" },
      });
    git("init", "-q", "-b", "main");
    writeFileSync(`${repo}/a.txt`, "one\n");
    git("add", "a.txt");
    git("commit", "-q", "--no-verify", "-m", "start");
    const head = String(git("rev-parse", "HEAD")).trim();
    writeFileSync(`${repo}/a.txt`, fileText);
    writeFileSync(
      `${temp}/subrosa/events.jsonl`,
      `${JSON.stringify({ type: "message.completed", text: answerText, interim: false })}\n${JSON.stringify({ type: "run.finished", status: "completed" })}\n`,
    );
    // A `gh` that records the comment it was asked to post.
    mkdirSync(`${root}/bin`);
    writeFileSync(
      `${root}/bin/gh`,
      `#!/bin/bash\nwhile [ $# -gt 0 ]; do if [ "$1" = --body-file ]; then cp "$2" "${root}/posted.md"; fi; shift; done\n`,
    );
    chmodSync(`${root}/bin/gh`, 0o755);
    const env = {
      PATH: `${root}/bin:/opt/homebrew/bin:/usr/bin:/bin`,
      HOME: root,
      GIT_CONFIG_NOSYSTEM: "1",
      RUNNER_TEMP: temp,
      KEY,
      HEAD_SHA: head,
      GH_TOKEN: "x",
      REPO: "o/r",
      NUMBER: "1",
    };
    const run = (script: string) =>
      spawnSync("bash", ["-c", script], { cwd: repo, env, encoding: "utf8" }) as {
        status: number;
      };
    const read = (path: string) => {
      try {
        return String(readFileSync(path, "utf8")).trim();
      } catch {
        return "";
      }
    };
    return { root, temp, head, run, read };
  }

  it("passes a clean answer and a clean change", () => {
    const bench = scratch("Done: I added a flag.", "two\n");
    expect(bench.run(check).status).toBe(0);
    expect(bench.read(`${bench.temp}/subrosa/verdict`)).toBe("clean");
    expect(bench.read(`${bench.temp}/subrosa/scanned`)).not.toBe(bench.head);
    expect(bench.run(answer).status).toBe(0);
    expect(bench.read(`${bench.root}/posted.md`)).toContain("Done: I added a flag.");
  });

  for (const [what, answerText, fileText] of [
    ["a key-shaped value in the answer", "Here: cdm_ABCDEFGH12345", "two\n"],
    ["the key's value in the answer", `the key is ${KEY}`, "two\n"],
    ["the key's value in a pushed file", "Done.", `token=${KEY}\n`],
    ["a key-shaped value in a pushed file", "Done.", "KEY=cdm_0123456789abcdef\n"],
  ]) {
    it(`withholds ${what}, posts the fixed sentence and fails`, () => {
      const bench = scratch(answerText ?? "", fileText ?? "");
      expect(bench.run(check).status).not.toBe(0);
      expect(bench.read(`${bench.temp}/subrosa/verdict`)).toBe("withheld");
      expect(bench.run(answer).status).not.toBe(0);
      const posted = bench.read(`${bench.root}/posted.md`);
      expect(posted).toContain("the answer was withheld: it contained a secret.");
      expect(posted).not.toContain("cdm_");
      expect(posted).not.toContain(KEY);
    });
  }

  it("posts nothing of the answer when the check did not run", () => {
    const bench = scratch("Here: cdm_ABCDEFGH12345", "two\n");
    expect(bench.run(answer).status).not.toBe(0);
    const posted = bench.read(`${bench.root}/posted.md`);
    expect(posted).not.toContain("cdm_");
    expect(posted).toContain("could not be checked");
  });
});
