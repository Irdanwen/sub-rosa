import { expect, test } from "@playwright/test";

// Lot C2.1: a Code mode run's tool rows, one per call, in the code lab.
test.beforeEach(async ({ page }) => {
  await page.goto("/code-lab.html?surface=tools");
  await expect(page.locator("[data-code-kind]").first()).toBeVisible();
});

test("a modification shows its file, counts, strategy, formatter and compact diff", async ({
  page,
}) => {
  const exact = page.locator('[data-code-kind="edit"]').nth(0);
  await expect(exact.locator("summary")).toContainText("src-tauri/src/db/migrations.rs");
  await expect(exact.locator("summary")).toContainText("+6");
  await expect(exact.locator("summary")).toContainText("-1");
  await expect(exact.getByText("Exact", { exact: true })).toBeVisible();
  await expect(exact.getByText("Formatted by rustfmt")).toBeVisible();
  await exact.locator("summary").click();
  await expect(exact.locator(".code-tool-diff")).toContainText("TransactionBehavior::Immediate");

  const approximate = page.locator('[data-code-kind="edit"]').nth(1);
  await expect(approximate.getByText("Approximate edit")).toBeVisible();
  await expect(approximate.getByText("1 warning")).toBeVisible();
  await approximate.locator("summary").click();
  await expect(approximate.locator(".code-tool-diagnostics")).toContainText(
    "unused import: `TransactionBehavior`",
  );
});

test("a command's output streams into a terminal that only reads", async ({ page }) => {
  const shell = page.locator('[data-code-kind="shell"]').first();
  await expect(shell.locator("summary")).toContainText("cargo test -p os-june db::migrations");
  await expect(shell.getByText("Exit code 0")).toBeVisible();
  await shell.locator("summary").click();
  const terminal = shell.locator(".code-terminal[data-mounted] .xterm");
  await expect(terminal).toBeVisible();
  await expect(shell.locator(".xterm-rows")).toContainText("test result: ok. 23 passed");
  // Read only: typing into it changes nothing.
  await terminal.click();
  await page.keyboard.type("rm -rf /");
  await expect(shell.locator(".xterm-rows")).not.toContainText("rm -rf");

  const failed = page.locator('[data-code-kind="shell"]').nth(1);
  await expect(failed.getByText("Exit code 2")).toHaveAttribute("data-tone", "danger");
});

test("a read opens its lines and a search opens each hit at its line", async ({ page }) => {
  const read = page.locator('[data-code-kind="read"]');
  await expect(read.locator("summary")).toContainText("Lines 1 to 140");
  await read.locator("summary").click();
  await read.getByRole("button", { name: /Show lines 1 to 140/ }).click();
  await expect(read.locator(".code-glimpse-lines")).toContainText("// line 140");
  await expect(read.locator(".code-glimpse-line[data-marked]")).toHaveCount(140);

  const search = page.locator('[data-code-kind="search"]');
  await expect(search.locator("summary")).toContainText("2 results");
  await search.locator("summary").click();
  await search.getByRole("button", { name: /fts\.rs:4/ }).click();
  const marked = search.locator(".code-glimpse-line[data-marked]");
  await expect(marked).toHaveCount(1);
  await expect(marked).toContainText("CREATE VIRTUAL TABLE notes_fts");
});
