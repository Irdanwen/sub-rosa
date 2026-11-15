import { expect, type Page, test } from "@playwright/test";

// Lot C2.2: the review by hunk, in the code lab (thirty changed files).
type Lab = {
  review: {
    files: { path: string; hunks: string[] }[];
    acted: { action: string }[];
    slowMs: number;
  };
  sent: { text: string }[];
};

const lab = (page: Page) =>
  page.evaluate(() => (window as unknown as { __codeLab: Lab }).__codeLab);

test.beforeEach(async ({ page }) => {
  await page.goto("/code-lab.html?surface=review");
  await expect(page.locator("[data-hunk]").first()).toBeVisible();
});

test("a review of thirty files is done entirely from the keyboard", async ({ page }) => {
  const before = await lab(page);
  const total = before.review.files.reduce((sum, file) => sum + file.hunks.length, 0);
  expect(before.review.files.length).toBe(30);
  // Every third part is reverted (R twice), the others kept (A); no mouse.
  for (let done = 0; done < total; done += 1) {
    await page.keyboard.press("j");
    const focused = page.locator("[data-hunk][data-focused]");
    await expect(focused).toBeFocused();
    if (done % 3 === 2) {
      await page.keyboard.press("r");
      await expect(focused.getByRole("button", { name: "Revert this part?" })).toBeVisible();
      await page.keyboard.press("r");
    } else {
      await page.keyboard.press("a");
    }
    await expect
      .poll(async () => (await lab(page)).review.acted.length, { timeout: 5000 })
      .toBe(done + 1);
  }
  await expect(page.getByText("No changes since Code mode started.")).toBeVisible();
  const after = await lab(page);
  expect(after.review.acted.filter((act) => act.action === "revert").length).toBe(
    Math.floor(total / 3),
  );
});

test("the review sits in the side panel, and its keys act only there", async ({ page }) => {
  const panel = page.getByRole("complementary", { name: /Changes in/ });
  await expect(panel).toBeVisible();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  expect(await page.evaluate(() => document.body.dataset.codeReview)).toBe("open");
  // A click in the page outside the panel: J is no longer the review's.
  await page.mouse.click(10, 10);
  await page.keyboard.press("j");
  await expect(page.locator("[data-hunk][data-focused]")).toHaveCount(0);
  // Back in the panel, it is.
  await panel.getByRole("heading").click();
  await page.keyboard.press("j");
  await expect(page.locator("[data-hunk][data-focused]")).toBeFocused();
});

test("a repository that appeared is first, at the highest risk, and kept only on a second click", async ({
  page,
}) => {
  await page.goto("/code-lab.html?surface=review&appeared=1");
  const repos = page.getByRole("region", { name: "Git repositories that appeared" });
  await expect(repos).toBeVisible();
  await expect(repos).toHaveAttribute("data-risk", "high");
  await expect(repos).toContainText("A git repository appeared in your project during the run.");
  await expect(repos).toContainText("vendor/nested/.git");
  const keep = repos.getByRole("listitem").filter({ hasText: "docs" }).getByRole("button");
  await keep.click();
  await expect(keep).toHaveText("Keep it: I checked what it runs");
  expect(
    await page.evaluate(
      () =>
        (window as unknown as { __codeLab: { review: { kept: string[] } } }).__codeLab.review.kept,
    ),
  ).toEqual([]);
  await keep.click();
  await expect(repos.getByText("docs", { exact: true })).toHaveCount(0);
  await expect(repos).toContainText("vendor/nested/.git");
});

test("one action at a time: while a part is kept, every part waits", async ({ page }) => {
  await page.evaluate(() => {
    (window as unknown as { __codeLab: Lab }).__codeLab.review.slowMs = 800;
  });
  const keeps = page.getByRole("button", { name: "Keep this part" });
  await keeps.nth(0).click();
  await expect(keeps.nth(1)).toBeDisabled();
  await keeps.nth(1).click({ force: true });
  await expect.poll(async () => (await lab(page)).review.acted.length).toBe(1);
  await expect(keeps.first()).toBeEnabled();
  await page.waitForTimeout(900);
  expect((await lab(page)).review.acted.length).toBe(1);
});

test("shape changes can be hidden, and each part says its risk", async ({ page }) => {
  const shape = page.locator('[data-hunk][data-risk="shape"]');
  const all = await page.locator("[data-hunk]").count();
  await expect(shape.first()).toBeVisible();
  await expect(page.locator('[data-hunk][data-risk="medium"]').first()).toContainText(
    "Medium risk",
  );
  await expect(page.locator('[data-hunk][data-risk="low"]').first()).toContainText("Low risk");
  await page.getByLabel("Hide shape changes").check();
  await expect(shape).toHaveCount(0);
  expect(await page.locator("[data-hunk]").count()).toBeLessThan(all);
  await expect(page.getByText("1 shape change hidden").first()).toBeVisible();
  // The keyboard skips what is hidden.
  await page.keyboard.press("j");
  await page.keyboard.press("j");
  await page.keyboard.press("j");
  await expect(page.locator("[data-hunk][data-focused]")).not.toHaveAttribute("data-risk", "shape");
});

test("a comment on a part goes to the assistant with Ask for a fix", async ({ page }) => {
  await page.keyboard.press("j");
  await page.keyboard.press("c");
  const box = page.getByLabel("Your comment on this part");
  await expect(box).toBeFocused();
  await box.fill("Keep the old name: other callers use it.");
  await page.keyboard.press("ControlOrMeta+Enter");
  await expect(page.locator(".code-hunk-comment")).toHaveText(
    "Keep the old name: other callers use it.",
  );
  await page.getByRole("button", { name: "Ask for a fix (1)" }).click();
  await expect(page.getByText("Your comments were sent to the assistant.")).toBeVisible();
  const sent = (await lab(page)).sent;
  expect(sent).toHaveLength(1);
  expect(sent[0]?.text).toContain("src-tauri/src/db/migrations.rs, lines 40 to 45");
  expect(sent[0]?.text).toContain("Keep the old name: other callers use it.");
  expect(sent[0]?.text).toContain("@@ -40,2 +40,6 @@");
});
