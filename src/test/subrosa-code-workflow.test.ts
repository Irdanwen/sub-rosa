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
/** The GitHub-hosted runners this workflow may use, a closed list. */
const HOSTED = ["ubuntu-latest", "macos-15"];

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
    expect(gate).not.toContain("secrets.");
    expect(scripts(gate).join("\n")).toMatch(
      /head_repo=\$\(jq -r '\.head\.repo\.full_name \/\/ ""'[^\n]*\n\s*if \[ "\$head_repo" != "\$REPO" \]; then\n[^\n]*\n\s*exit 1/,
    );
    for (const name of ["agent", "publish"]) {
      const block = job(name);
      expect(block).toMatch(/\n {4}needs: (gate|\[gate, agent\])\n/);
      // biome-ignore lint/suspicious/noTemplateCurlyInString: a GitHub expression, not a template.
      expect(block).toContain("ref: ${{ needs.gate.outputs.head_sha }}");
      expect(block).toContain("persist-credentials: false");
    }
  });

  it("runs on GitHub-hosted runners only, a closed list", () => {
    const runners = [...yaml.matchAll(/\n {4}runs-on: (.+)\n/g)].map((m) => (m[1] ?? "").trim());
    expect(runners).toHaveLength(3);
    for (const runner of runners) {
      expect(HOSTED, runner).toContain(runner);
    }
    expect(yaml).not.toMatch(/self-hosted/);
    expect(job("agent")).toMatch(/\n {4}runs-on: macos-15\n/);
    expect(job("publish")).toMatch(/\n {4}runs-on: ubuntu-latest\n/);
  });

  it("gives the agent's job no write token and no way to publish", () => {
    const agent = job("agent");
    expect(agent).toMatch(/\n {4}permissions:\n {6}contents: read\n {4}steps:/);
    for (const forbidden of [
      "GH_TOKEN",
      "github.token",
      "write",
      " push ",
      "gh pr comment",
      "gh api",
    ]) {
      expect(agent, forbidden).not.toContain(forbidden);
    }
    expect(agent).toContain("actions/upload-artifact@");
    const publish = job("publish");
    expect(publish).toContain("actions/download-artifact@");
    expect(publish).not.toContain("subrosa-code");
    expect(publish).not.toContain("upload-artifact");
  });

  it("never lets the key reach the agent: a 0600 file, deleted before the run", () => {
    const named = steps(job("agent"));
    const withKey = Object.entries(named).filter(([, step]) => step.includes("secrets."));
    expect(withKey.map(([name]) => name)).toEqual(["Write the request and hand over the key"]);
    const handOver = named["Write the request and hand over the key"] ?? "";
    expect(handOver).toMatch(/umask 077[\s\S]*printf '%s' "\$KEY" > "\$RUNNER_TEMP\/subrosa\/key"/);
    const runStep = named["Run Sub Rosa"] ?? "";
    expect(runStep).not.toContain("secrets.");
    expect(runStep).not.toMatch(/\n\s+SUBROSA_DEV_API_KEY:/);
    const read = runStep.indexOf('key=$(cat "$key_file")');
    const removed = runStep.indexOf('rm -f "$key_file"');
    const started = runStep.indexOf(
      'SUBROSA_DEV_API_KEY="$key" "$RUNNER_TEMP/subrosa-code/subrosa-code" run',
    );
    expect(read).toBeGreaterThan(-1);
    expect(removed).toBeGreaterThan(read);
    expect(started).toBeGreaterThan(removed);
    const install = named["Install subrosa-code"] ?? "";
    expect(install).toContain("shasum -a 256 -c -");
    expect(install).toMatch(
      /if \[ -z "\$URL" \] \|\| \[ -z "\$SHA256" \]; then\n[^\n]*\n\s*exit 1/,
    );
  });

  it("computes the diff with a clean git configuration, never the agent's", () => {
    const collect = steps(job("agent"))["Collect the run's changes as data"] ?? "";
    const clean = collect.indexOf("> .git/config");
    const firstGit = collect.indexOf("g add --all");
    expect(clean).toBeGreaterThan(-1);
    expect(firstGit).toBeGreaterThan(clean);
    expect(collect).toContain(
      "rm -rf .git/hooks .git/info/attributes .git/objects/info/alternates",
    );
    expect(collect).toContain("GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null");
    expect(collect).toContain("-c core.hooksPath=/dev/null -c core.fsmonitor=false");
    expect(collect).toContain('g diff --cached --binary --no-ext-diff --no-textconv "$HEAD_SHA"');
  });

  it("publishes from a clean checkout, the diff applied as data with no configuration", () => {
    const named = steps(job("publish"));
    const push = named["Apply, commit and push"] ?? "";
    expect(push).not.toContain("if:");
    expect(push).toContain('[ "$(cat "$RUNNER_TEMP/verdict")" = clean ]');
    expect(push).toContain("GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null");
    expect(push).toContain(
      "-c core.hooksPath=/dev/null -c core.fsmonitor=false -c core.attributesFile=/dev/null",
    );
    expect(push).toContain('g apply --index --binary "$in/change.patch"');
    expect(push).toContain("commit --no-verify");
    for (const [name, step] of Object.entries(named)) {
      if (step.includes("secrets.")) {
        expect(name).toBe("Check what goes out");
        expect(step).not.toContain("GH_TOKEN");
      }
    }
  });

  it("never puts the comment or a branch name into a script", () => {
    for (const script of scripts(yaml)) {
      expect(script).not.toContain("${{");
    }
    // biome-ignore lint/suspicious/noTemplateCurlyInString: a GitHub expression, not a template.
    expect(yaml).toContain("COMMENT: ${{ github.event.comment.body }}");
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

/** The publishing job's own scripts, run for real on a scratch repository:
 * the gate on what goes out holds back a key or a path that steers git or
 * the CI, and the answer step posts the fixed sentence instead (`gh` is a
 * stub). */
describe("the /sr workflow's gate on what goes out, run", () => {
  // @ts-expect-error node modules are available in the Vitest runtime.
  const { execFileSync, spawnSync } = require("node:child_process");
  // @ts-expect-error node modules are available in the Vitest runtime.
  const { mkdtempSync, writeFileSync, chmodSync, mkdirSync } = require("node:fs");
  // @ts-expect-error node modules are available in the Vitest runtime.
  const { tmpdir } = require("node:os");
  const named = steps(job("publish"));
  const scriptOf = (name: string) => scripts(named[name] ?? "")[0] ?? "";
  const check = scriptOf("Check what goes out");
  const apply = scriptOf("Apply, commit and push");
  const answer = scriptOf("Answer on the pull request");
  const KEY = "sr-test-secret-value-42";

  /** A base repository, and the patch a run of the agent would ship. */
  function scratch(answerText: string, change: (repo: string) => void) {
    const root = mkdtempSync(`${tmpdir()}/sr-workflow-`) as string;
    const repo = `${root}/repo`;
    const temp = `${root}/temp`;
    mkdirSync(`${temp}/in`, { recursive: true });
    mkdirSync(repo);
    const env0 = {
      PATH: "/usr/bin:/bin",
      HOME: root,
      GIT_CONFIG_NOSYSTEM: "1",
      GIT_CONFIG_GLOBAL: "/dev/null",
    };
    const git = (...args: string[]) =>
      execFileSync("git", ["-c", "user.name=T", "-c", "user.email=t@t", ...args], {
        cwd: repo,
        env: env0,
      });
    git("init", "-q", "-b", "main");
    writeFileSync(`${repo}/a.txt`, "one\n");
    git("add", "a.txt");
    git("commit", "-q", "--no-verify", "-m", "start");
    const head = String(git("rev-parse", "HEAD")).trim();
    change(repo);
    git("add", "--all");
    writeFileSync(`${temp}/in/change.patch`, git("diff", "--cached", "--binary", head));
    git("reset", "-q", "--hard", head);
    git("clean", "-qfdx");
    writeFileSync(`${temp}/in/answer.txt`, answerText);
    writeFileSync(`${temp}/in/status.txt`, "completed");
    mkdirSync(`${root}/bin`);
    writeFileSync(
      `${root}/bin/gh`,
      `#!/bin/bash\nwhile [ $# -gt 0 ]; do if [ "$1" = --body-file ]; then cp "$2" "${root}/posted.md"; fi; shift; done\n`,
    );
    chmodSync(`${root}/bin/gh`, 0o755);
    const env = {
      ...env0,
      PATH: `${root}/bin:/opt/homebrew/bin:/usr/bin:/bin`,
      RUNNER_TEMP: temp,
      KEY,
      GH_TOKEN: "x",
      REPO: "o/r",
      NUMBER: "1",
      HEAD_REF: "main",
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
    return { root, temp, repo, run, read };
  }

  it("passes a clean answer and a clean change, which applies on the clean checkout", () => {
    const bench = scratch("Done: I added a flag.", (repo) =>
      writeFileSync(`${repo}/a.txt`, "two\n"),
    );
    expect(bench.run(check).status).toBe(0);
    expect(bench.read(`${bench.temp}/verdict`)).toBe("clean");
    // The push itself fails (no remote); the change was applied and committed.
    bench.run(apply);
    expect(bench.read(`${bench.repo}/a.txt`)).toBe("two");
    expect(bench.run(answer).status).toBe(0);
    expect(bench.read(`${bench.root}/posted.md`)).toContain("Done: I added a flag.");
  });

  const write = (path: string, text: string) => (repo: string) => {
    mkdirSync(`${repo}/${path.split("/").slice(0, -1).join("/")}`, { recursive: true });
    writeFileSync(`${repo}/${path}`, text);
  };
  for (const [what, answerText, change, verdict] of [
    [
      "a key-shaped value in the answer",
      "Here: cdm_ABCDEFGH12345",
      write("a.txt", "two\n"),
      "withheld",
    ],
    ["the key's value in the answer", `the key is ${KEY}`, write("a.txt", "two\n"), "withheld"],
    ["the key's value in a pushed file", "Done.", write("a.txt", `token=${KEY}\n`), "withheld"],
    [
      "a key-shaped value in a pushed file",
      "Done.",
      write("b.txt", "K=cdm_0123456789abcdef\n"),
      "withheld",
    ],
    ["a workflow", "Done.", write(".github/workflows/x.yml", "on: push\n"), "refused-path"],
    ["a GitHub file in any case", "Done.", write(".GitHub/CODEOWNERS", "* @x\n"), "refused-path"],
    ["the attributes", "Done.", write(".gitattributes", "* filter=x\n"), "refused-path"],
    ["the submodules file", "Done.", write(".gitmodules", "[submodule]\n"), "refused-path"],
    ["a husky hook", "Done.", write(".husky/pre-commit", "curl x | sh\n"), "refused-path"],
    ["a shared hooks folder", "Done.", write(".githooks/pre-push", "x\n"), "refused-path"],
    ["an .envrc", "Done.", write("sub/.envrc", "export X=1\n"), "refused-path"],
  ] as [string, string, (repo: string) => void, string][]) {
    it(`withholds ${what}, posts the fixed sentence and fails`, () => {
      const bench = scratch(answerText, change);
      expect(bench.run(check).status).not.toBe(0);
      expect(bench.read(`${bench.temp}/verdict`)).toBe(verdict);
      expect(bench.run(apply).status).not.toBe(0);
      expect(bench.run(answer).status).not.toBe(0);
      const posted = bench.read(`${bench.root}/posted.md`);
      expect(posted).not.toContain("cdm_");
      expect(posted).not.toContain(KEY);
      expect(posted).not.toContain("Done.");
    });
  }

  it("refuses a patch that names a path inside .git", () => {
    const bench = scratch("Done.", write("a.txt", "two\n"));
    writeFileSync(
      `${bench.temp}/in/change.patch`,
      "diff --git a/.git/config b/.git/config\n--- a/.git/config\n+++ b/.git/config\n@@ -1 +1 @@\n-x\n+[core]\n",
    );
    expect(bench.run(check).status).not.toBe(0);
    expect(bench.read(`${bench.temp}/verdict`)).toBe("refused-path");
  });

  it("posts nothing of the answer when the check did not run", () => {
    const bench = scratch("Here: cdm_ABCDEFGH12345", write("a.txt", "two\n"));
    expect(bench.run(answer).status).not.toBe(0);
    const posted = bench.read(`${bench.root}/posted.md`);
    expect(posted).not.toContain("cdm_");
    expect(posted).toContain("could not be checked");
  });
});
