#!/usr/bin/env node
/**
 * Rewrites `src-tauri/src/code/team/privacy.json` from the operator's public
 * catalog (a plain GET, no key, no cost).
 *
 *   node scripts/code-team-privacy.mjs           # rewrite the file
 *   node scripts/code-team-privacy.mjs --check   # fail when the file is behind the catalog
 *   node scripts/code-team-privacy.mjs --from catalog.json   # read a saved answer instead
 *
 * The file is what the team's roles are held to (C7.7, ADR-0132): a confidential
 * team's file may not name a model it knows as not private. `models` is every
 * text model the catalog serves, with what it declares of its privacy and
 * whether it is optimized for code. `notServed` is every model of
 * `families.json` the catalog does not serve at `checkedAt`: the family table
 * keeps them (a pin or an older file may name one), the catalog does not know
 * them, so the operator declares nothing of them and the live catalog decides
 * at run time. The Rust test `privacy_file_covers_every_family_model` holds the two
 * files together.
 *
 * `--check` is for a person or a scheduled job: it needs the network, so no
 * test runs it.
 */
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const TEAM = join(ROOT, "src-tauri/src/code/team");
const URL = process.env.SUBROSA_OPERATOR_CATALOG || "https://carpe-diem.xyz/api/operator/v1/models";
const SOURCE = "the operator's public catalog (GET /v1/models, text models)";

const args = process.argv.slice(2);
const check = args.includes("--check");
const from = args.includes("--from") ? args[args.indexOf("--from") + 1] : null;

const catalog = from
  ? JSON.parse(readFileSync(from, "utf8"))
  : await fetch(URL).then((response) => {
      if (!response.ok) throw new Error(`${URL}: ${response.status}`);
      return response.json();
    });

const text = (catalog.data ?? []).filter((model) => model.carpe_diem_type === "text");
if (text.length < 50)
  throw new Error(`only ${text.length} text models: refusing to write a thin table`);

const models = {};
for (const model of [...text].sort((a, b) => (a.id < b.id ? -1 : 1))) {
  models[model.id] = {
    privacy: String(model.privacy ?? "none"),
    code: model.capabilities?.optimizedForCode === true,
  };
}

const families = JSON.parse(readFileSync(join(TEAM, "families.json"), "utf8")).families;
const known = new Set(Object.values(families).flat());
const notServed = [...known].filter((id) => !(id in models)).sort();

const path = join(TEAM, "privacy.json");
const before = JSON.parse(readFileSync(path, "utf8"));
const today = new Date().toISOString().slice(0, 10);
const next = {
  version: 1,
  checkedAt: today,
  source: SOURCE,
  models,
  notServed,
};

const same = (a, b) =>
  JSON.stringify({ ...a, checkedAt: "" }) === JSON.stringify({ ...b, checkedAt: "" });
if (check) {
  if (!same(before, next)) {
    console.error("privacy.json is behind the catalog: run node scripts/code-team-privacy.mjs");
    process.exit(1);
  }
  console.log(`privacy.json matches the catalog (${Object.keys(models).length} models)`);
} else {
  // Keep the date of the last real change: a rewrite that changes nothing is not a new check.
  if (same(before, next)) next.checkedAt = before.checkedAt;
  writeFileSync(path, `${JSON.stringify(next, null, 1)}\n`);
  console.log(
    `privacy.json: ${Object.keys(models).length} models, ${notServed.length} family models not served`,
  );
}
