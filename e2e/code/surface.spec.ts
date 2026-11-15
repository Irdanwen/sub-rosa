import { expect, type Page, test } from "@playwright/test";

// Lots C2.4 to C2.7: the session bar, the dock and the keyboard, in the
// code lab (a chat in Code mode on /work/sub-rosa).
type Lab = {
  session: {
    mode: string;
    typed: string[];
    opened: { path: string; line: number; editor: string }[];
    saved: { path: string; content: string }[];
  };
  sent: { text: string }[];
  approved: string[];
  calls: { cmd: string; args: { request?: Record<string, unknown> } }[];
};

const lab = (page: Page) =>
  page.evaluate(() => (window as unknown as { __codeLab: Lab }).__codeLab);
const bar = (page: Page) => page.locator(".code-lab-bar");
const dock = (page: Page) => page.locator(".code-dock");

test.beforeEach(async ({ page }) => {
  await page.goto("/code-lab.html?surface=session");
  await expect(bar(page).getByRole("button", { name: "Terminal" })).toBeVisible();
});

test("your terminal opens in the folder, is not the assistant's, and follows the theme", async ({
  page,
}) => {
  await bar(page).getByRole("button", { name: "Terminal" }).click();
  await expect(dock(page)).toBeVisible();
  await expect(
    dock(page).getByText(
      "Your terminal: it runs as you, outside the assistant's sandbox, and the assistant never reads it.",
    ),
  ).toBeVisible();
  const terminal = dock(page).locator(".code-person-terminal .xterm");
  await expect(terminal).toBeVisible();
  await expect(dock(page).locator(".xterm-rows")).toContainText("sub-rosa %");
  await terminal.click();
  await page.keyboard.type("ls");
  await page.keyboard.press("Enter");
  await expect.poll(async () => (await lab(page)).session.typed.join("")).toBe("ls\r");
  const opened = (await lab(page)).calls.find((call) => call.cmd === "code_terminal_open");
  expect(opened?.args.request).toMatchObject({ folder: "/work/sub-rosa" });
  // The theme changes: the terminal's colours follow.
  const background = () =>
    page.evaluate(
      () =>
        getComputedStyle(
          document.querySelector(".code-person-terminal .xterm-scrollable-element") as Element,
        ).backgroundColor,
    );
  const light = await background();
  await page.evaluate(() => {
    document.documentElement.dataset.theme = "dark";
  });
  await expect.poll(background).not.toBe(light);
  // Closed and opened again, the same shell is there.
  await dock(page).getByRole("button", { name: "Close the panel" }).click();
  await bar(page).getByRole("button", { name: "Terminal" }).click();
  expect((await lab(page)).calls.filter((call) => call.cmd === "code_terminal_open")).toHaveLength(
    1,
  );
});

test("the dock never covers the chat's composer (audit P2, M-2)", async ({ page }) => {
  const composer = page.getByRole("textbox", { name: "Message" });
  const covered = () =>
    page.evaluate(() => {
      const box = document.querySelector(".code-lab-composer")?.getBoundingClientRect();
      if (!box) return null;
      const hit = document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2);
      return Boolean(hit?.closest(".code-dock"));
    });
  await expect(composer).toBeVisible();
  await bar(page).getByRole("button", { name: "Terminal" }).click();
  await expect(dock(page)).toBeVisible();
  expect(await covered()).toBe(false);
  const composerBox = await composer.boundingBox();
  const dockBox = await dock(page).boundingBox();
  expect((composerBox?.y ?? 0) + (composerBox?.height ?? 0)).toBeLessThanOrEqual(dockBox?.y ?? 0);
  await composer.fill("Still here");
  await expect(composer).toHaveValue("Still here");
});

test("your terminal waits for a project you trust, and says so", async ({ page }) => {
  await page.goto("/code-lab.html?surface=session&trust=0");
  await bar(page).getByRole("button", { name: "Terminal" }).click();
  await expect(dock(page).getByRole("alert")).toHaveText(
    "The terminal opens once you trust this project.",
  );
  await expect(dock(page).locator(".code-person-terminal-host")).toBeHidden();
});

test("Plan reads only, its plan is approved into Build, and Auto says why it waits", async ({
  page,
}) => {
  const modes = bar(page).getByRole("radiogroup", { name: "Run mode" });
  await expect(modes.getByRole("radio", { name: "Build" })).toHaveAttribute("aria-checked", "true");
  // Offered, not available: aria-disabled, so it still says why when pressed.
  await modes.getByRole("radio", { name: "Auto" }).click({ force: true });
  await expect(
    bar(page).getByText(
      "Auto is not available yet: it needs an action judge and the egress proxy.",
    ),
  ).toBeVisible();
  expect((await lab(page)).session.mode).toBe("build");
  await modes.getByRole("radio", { name: "Plan" }).click();
  await expect(modes.getByRole("radio", { name: "Plan" })).toHaveAttribute("aria-checked", "true");
  await expect(dock(page).locator(".code-plan-text")).toContainText(
    "Take a lock around the creation",
  );
  await expect(
    dock(page).getByText("Plan mode: the assistant reads only, and writes its plan here."),
  ).toBeVisible();
  await dock(page).getByRole("button", { name: "Approve and switch to Build" }).click();
  await expect(modes.getByRole("radio", { name: "Build" })).toHaveAttribute("aria-checked", "true");
  const state = await lab(page);
  expect(state.session.mode).toBe("build");
  // The assistant is sent the plan the person read, not the file's name.
  expect(state.sent.at(-1)?.text).toContain("The plan below is approved");
  expect(state.sent.at(-1)?.text).toContain("3. Take a lock around the creation");
  // The budget sits in the same bar.
  await expect(bar(page).locator(".code-guards-budget")).toBeVisible();
});

test("a plan changed after you read it is not approved: the new one is shown", async ({ page }) => {
  const modes = bar(page).getByRole("radiogroup", { name: "Run mode" });
  await modes.getByRole("radio", { name: "Plan" }).click();
  await expect(dock(page).locator(".code-plan-text")).toContainText("Take a lock");
  // The assistant rewrites the plan between the reading and the click.
  await page.evaluate(() => {
    const state = (
      window as unknown as { __codeLab: { session: { files: Record<string, string> } } }
    ).__codeLab;
    state.session.files["/work/sub-rosa/.subrosa/plan.md"] =
      "1. Delete the database and start again\n";
  });
  const sent = (await lab(page)).sent.length;
  await dock(page).getByRole("button", { name: "Approve and switch to Build" }).click();
  await expect(
    dock(page).getByText(
      "The plan changed since you read it. This is the new one: read it, then approve it.",
    ),
  ).toBeVisible();
  await expect(dock(page).locator(".code-plan-text")).toContainText("Delete the database");
  await expect(modes.getByRole("radio", { name: "Plan" })).toHaveAttribute("aria-checked", "true");
  const state = await lab(page);
  expect(state.session.mode).toBe("plan");
  expect(state.sent.length).toBe(sent);
});

test("the files: a tree, a small change saved, and your editor at the cursor's line", async ({
  page,
}) => {
  await bar(page).getByRole("button", { name: "Files" }).click();
  const tree = dock(page).getByRole("navigation", { name: "Files of the working folder" });
  await expect(tree.getByText(".git")).toHaveCount(0);
  await tree.getByText("src-tauri", { exact: true }).click();
  await tree.getByText("src", { exact: true }).click();
  await tree.getByText("db", { exact: true }).click();
  await tree.getByRole("button", { name: "fts.rs" }).click();
  const editor = dock(page).locator(".code-viewer .cm-content");
  await expect(editor).toContainText("pub fn create");
  await dock(page).locator(".cm-line").nth(2).click();
  await page.keyboard.press("End");
  await page.keyboard.type(" // checked");
  await dock(page).getByRole("button", { name: "Save" }).click();
  await expect(
    dock(page).getByText("Saved. The timeline lists it as a change by hand."),
  ).toBeVisible();
  const saved = (await lab(page)).session.saved;
  expect(saved.at(-1)?.path).toBe("src-tauri/src/db/fts.rs");
  expect(saved.at(-1)?.content).toContain("pub fn create(conn: &Connection) { // checked");
  await dock(page).getByRole("combobox", { name: "Your editor" }).selectOption("zed");
  await dock(page).getByRole("button", { name: "Open in Zed (⌘O)" }).click();
  await expect.poll(async () => (await lab(page)).session.opened.length).toBe(1);
  expect((await lab(page)).session.opened[0]).toMatchObject({
    path: "src-tauri/src/db/fts.rs",
    line: 3,
    editor: "zed",
  });
});

test("the keyboard map is in the palette, and each shortcut acts", async ({ page }) => {
  const palette = page.getByRole("list", { name: "Palette" });
  for (const [label, shortcut] of [
    ["Review the changes part by part", "J K · A R · C"],
    ["Switch between Plan and Build", "⇧Tab"],
    ["Approve once", "⌘↵"],
    ["Stop the assistant", "Esc"],
    ["Open your terminal", "⌃`"],
    ["Go back one step", "⌘Z"],
    ["Open in your editor", "⌘O"],
  ]) {
    await expect(palette.locator("li", { hasText: label })).toContainText(shortcut);
  }
  await page.keyboard.press("Control+Backquote");
  await expect(dock(page).getByRole("tab", { name: "Terminal" })).toHaveAttribute(
    "aria-selected",
    "true",
  );
  // ⌘Z: the rail, its way back open on the step before the last (6).
  await page.locator("body").click({ position: { x: 5, y: 5 } });
  await page.keyboard.press("ControlOrMeta+z");
  await expect(dock(page).getByRole("tab", { name: "Steps" })).toHaveAttribute(
    "aria-selected",
    "true",
  );
  await expect(dock(page).locator('[data-step="6"] .code-rail-chooser')).toBeVisible();
  // ⇧Tab with nothing focused: Plan.
  await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
  await page.keyboard.press("Shift+Tab");
  await expect.poll(async () => (await lab(page)).session.mode).toBe("plan");
  // ⌘↵: the waiting approval, once.
  await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
  await page.keyboard.press("ControlOrMeta+Enter");
  await expect.poll(async () => (await lab(page)).approved.length).toBe(1);
  // From the palette: the files.
  await palette.getByRole("button", { name: "Show the files" }).click();
  await expect(dock(page).getByRole("tab", { name: "Files" })).toHaveAttribute(
    "aria-selected",
    "true",
  );
});
