import { expect, type Page, test } from "@playwright/test";

// Lot C2.3: the run's rail and the way back, in the code lab.
type Lab = {
  rail: { steps: { n: number; rewoundTo?: number }[]; undone: number[]; drafts: string[] };
  calls: { cmd: string; args: { request?: Record<string, unknown> } }[];
};

const lab = (page: Page) =>
  page.evaluate(() => (window as unknown as { __codeLab: Lab }).__codeLab);
const item = (page: Page, n: number) => page.locator(`.code-rail-steps > li[data-step="${n}"]`);

test.beforeEach(async ({ page }) => {
  await page.goto("/code-lab.html?surface=rail");
  await expect(item(page, 1)).toBeVisible();
});

test("the rail shows each step with its cost and folds the empty partial ones", async ({
  page,
}) => {
  await expect(item(page, 1)).toContainText("1 file");
  await expect(item(page, 1)).toContainText("$0.04");
  // Steps 2 and 3 changed nothing visible: one line for 1 + 3 calls.
  await expect(item(page, 2)).toHaveAttribute("data-kind", "quiet");
  await expect(item(page, 2)).toContainText("4 calls changed nothing visible");
  await expect(item(page, 3)).toHaveCount(0);
  await expect(item(page, 4)).toContainText("Uncertain");
  await expect(item(page, 5)).toContainText("Changed by hand");
  await expect(item(page, 5).getByRole("button", { name: "Go back here" })).toHaveCount(0);
  await expect(item(page, 9)).toContainText("Went back to step 6");
});

test("a step a rewind undid stays folded and struck, and can be restored", async ({ page }) => {
  const undone = item(page, 7);
  await expect(undone).toHaveAttribute("data-kind", "undone");
  await expect(undone.locator("summary")).toHaveText("2 steps undone");
  await expect(undone.locator("summary")).toHaveCSS("text-decoration-line", "line-through");
  await undone.locator("summary").click();
  await undone.getByRole("button", { name: "Restore these steps" }).click();
  await expect(page.getByText(/Back at step 8\./)).toBeVisible();
  const restore = (await lab(page)).calls.filter((call) => call.cmd === "code_timeline_restore");
  expect(restore.at(-1)?.args.request).toMatchObject({ step: 8, includeUncertain: false });
  // Restored: 7 and 8 stand again, and the return to 6 is what is undone now.
  await expect(item(page, 7)).toHaveAttribute("data-kind", "step");
  await expect(item(page, 10)).toHaveAttribute("data-kind", "undone");
});

test("going back to a step for the code and the conversation", async ({ page }) => {
  await item(page, 4).getByRole("button", { name: "Go back here" }).click();
  const chooser = item(page, 4).locator(".code-rail-chooser");
  await chooser.getByLabel("Both").check();
  await chooser.getByRole("button", { name: "Go back to step 4" }).click();
  await expect(page.getByText(/Back at step 4\./)).toBeVisible();
  await expect(
    page.getByText("The conversation is back at this step. Your next message continues from here."),
  ).toBeVisible();
  const state = await lab(page);
  // Two later exchanges went (u3 and u4), and the earliest message removed is
  // back in the composer.
  expect(state.rail.undone).toEqual([2]);
  expect(state.rail.drafts).toEqual(["Add the fts module"]);
  expect(state.rail.steps.at(-1)).toMatchObject({ rewoundTo: 4 });
});

test("the conversation alone, and the code alone with the uncertain changes", async ({ page }) => {
  await item(page, 10).getByRole("button", { name: "Go back here" }).click();
  const chooser = item(page, 10).locator(".code-rail-chooser");
  await chooser.getByLabel("Conversation").check();
  await chooser.getByRole("button", { name: "Go back to step 10" }).click();
  await expect(page.getByText("The conversation already ends at this step.")).toBeVisible();
  expect((await lab(page)).calls.some((call) => call.cmd === "code_timeline_restore")).toBe(false);

  await item(page, 1).getByRole("button", { name: "Go back here" }).click();
  const first = item(page, 1).locator(".code-rail-chooser");
  await first.getByLabel("Also undo 1 change that may not be the assistant's").check();
  await first.getByRole("button", { name: "Go back to step 1" }).click();
  await expect(page.getByText(/Back at step 1\./)).toBeVisible();
  const restore = (await lab(page)).calls.filter((call) => call.cmd === "code_timeline_restore");
  expect(restore.at(-1)?.args.request).toMatchObject({ step: 1, includeUncertain: true });
  await expect(page.getByText("Kept as you left them: NOTES.md")).toBeVisible();
});
