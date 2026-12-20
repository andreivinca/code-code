import { test, expect } from "@playwright/test";
test.beforeEach(async ({ page }) => {
  await page.goto("/demo.html");
});
test("panels, resize, reset", async ({ page }) => {
  for (const name of ["Lead", "Projects", "Chat", "Editor", "Explorer"]) {
    const toggle = page.locator("footer").getByTitle(name, { exact: true });
    const panel = page.getByRole("region", { name, exact: true });
    await toggle.click();
    await expect(panel).toBeHidden();
    await toggle.click();
    await expect(panel).toBeVisible();
  }
  const handle = page.locator(".Projects .handle");
  const start = (await handle.boundingBox())!;
  await handle.hover();
  await page.mouse.down();
  await page.mouse.move(start.x - 65, 200);
  await page.mouse.up();
  expect((await handle.boundingBox())!.x).toBeLessThan(start.x - 50);
  await page.getByTitle("Menu", { exact: true }).click();
  await page.getByText("Reset layout").click();
  expect((await handle.boundingBox())!.x).toBeCloseTo(start.x);
});
test("Chat keeps the run controls above Explorer and restores the three columns", async ({
  page,
}) => {
  await page.goto("/demo.html?chat");
  const chat = page.getByRole("region", { name: "Chat" });
  const explorer = page.getByRole("region", { name: "Explorer" });
  await expect(page.getByRole("region", { name: "Projects" })).toBeVisible();
  await expect(page.getByRole("region")).toHaveCount(3);
  const right = (await explorer.boundingBox())!;
  expect((await chat.boundingBox())!.width).toBeGreaterThan(right.width * 2.5);
  for (const bar of [".top", "footer"]) {
    const ide = await page.locator(bar + " .ideBar").boundingBox();
    expect(ide!.x).toBeCloseTo(right.x);
  }
  await expect(page.locator(".top .config")).toBeVisible();
  await expect(page.locator(".top .tabs")).toHaveCount(0);
  await page.getByTitle("Run", { exact: true }).click();
  await expect(page.locator(".console")).toContainText("code 0");
  await page.getByTitle("Menu", { exact: true }).click();
  await page.getByText("Reset layout").click();
  await expect(page.locator(".Editor")).toBeHidden();
  await expect(page.locator(".Lead")).toBeHidden();
  await page.setViewportSize({ width: 390, height: 800 });
  await expect(page.getByRole("region")).toHaveCount(1);
  await expect(chat).toBeVisible();
  await page.setViewportSize({ width: 1200, height: 800 });
  await expect(page.getByRole("region")).toHaveCount(3);
  await expect(explorer).toBeVisible();
});
test("opens, edits, searches, switches project and closes tabs", async ({
  page,
}) => {
  await page.getByTitle("src/main.rs", { exact: true }).click();
  const editor = page.getByLabel("Code editor");
  await expect(editor).toHaveValue(/brightest/);
  await editor.fill("fn example() {}");
  await page.getByText("Changes", { exact: true }).click();
  await expect(page.locator(".Explorer")).toContainText("src/main.rs");
  await page
    .locator(".project")
    .filter({ hasText: "Orbit.dotNet.Api" })
    .click();
  await expect(editor).toHaveValue(/WebApplication/);
  await page.locator(".project").filter({ hasText: "starlight" }).click();
  await expect(editor).toHaveValue("fn example() {}");
  await page.getByTitle("Close src/main.rs").click();
  await expect(editor).toHaveValue(/Find the brightest/);
  await page.getByText("Search", { exact: true }).click();
  await page.getByPlaceholder("Search files and code").fill("fn example");
  await page.locator(".Explorer .row").click();
  await expect(editor).toHaveValue("fn example() {}");
});
test("simulated shell and chat history", async ({ page }) => {
  const terminal = page.locator(".console");
  await expect(terminal).toHaveText("$");
  await page.getByTitle("Close terminal").click();
  await page.getByTitle("Run", { exact: true }).click();
  await expect(terminal).toContainText("code 0");
  const command = page.getByLabel("Terminal command");
  await command.fill("git status");
  await command.press("Enter");
  await expect(terminal).toContainText(
    "$ git status\nOn branch main\nWorking tree clean\n$",
  );
  await command.fill("clear");
  await command.press("Enter");
  await expect(terminal).toHaveText("$");
  await page.getByText("Ran 2 commands").click();
  await expect(page.getByText(/head data/)).toBeVisible();
  await page.getByTitle("Stop", { exact: true }).click();
  const prompt = page.getByPlaceholder(/Ask Codex/);
  await prompt.fill("Run tests");
  await prompt.press("Enter");
  await page.getByText(/Import the star/).click();
  await page
    .locator(".thread")
    .filter({ hasText: "Rank the brightest" })
    .click();
  await expect(page.locator(".history").last()).toContainText(
    "Simulated build",
  );
});
test("phone explorer navigates to editor", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.locator("footer").getByTitle("Explorer").click();
  await page.getByTitle("README.md", { exact: true }).click();
  await expect(page.getByLabel("Code editor")).toHaveValue(/Getting started/);
  await expect(page.locator("section:visible")).toHaveCount(1);
});
test("the four non-SQL projects switch examples and terminal commands", async ({
  page,
}) => {
  const rows = page.locator(".project");
  await expect(rows).toHaveCount(5);
  for (const [name, file, command, output] of [
    ["Orbit.dotNet.Api", "Program.cs", "dotnet build", "Build succeeded"],
    ["sky-relay", "main.go", "go run .", "42 frames"],
    ["Field Notes", "Checklist.md", "ls", "Locations.csv"],
    ["starlight", "src/lib.rs", "cargo run", "Sirius"],
  ]) {
    await rows.filter({ hasText: name }).click();
    await expect(page.locator(".top .active button").first()).toHaveAttribute(
      "title",
      file,
    );
    if (name === "Orbit.dotNet.Api")
      await page.getByRole("button", { name: "Terminal", exact: true }).click();
    const input = page.getByLabel("Terminal command");
    await input.fill(command);
    await input.press("Enter");
    await expect(page.locator(".console")).toContainText(output);
  }
});
test("AI and IDE share one divider across toolbar, panes and status bar", async ({
  page,
}) => {
  const check = async () => {
    const left = await page
      .locator("article section:visible")
      .filter({ has: page.locator(".composer") })
      .last()
      .boundingBox();
    const editor = await page.locator(".Editor").boundingBox();
    expect(left!.x + left!.width).toBeCloseTo(editor!.x);
    for (const bar of [".top", "footer"]) {
      const ide = await page.locator(bar + " .ideBar").boundingBox();
      expect(ide!.x).toBeCloseTo(editor!.x);
    }
  };
  await check();
  const handle = page.locator(".Chat .handle");
  const start = (await handle.boundingBox())!;
  await handle.hover();
  await page.mouse.down();
  await page.mouse.move(start.x - 120, 260);
  await page.mouse.up();
  await check();
  await page.setViewportSize({ width: 1060, height: 800 });
  await check();
  await page.locator("footer").getByTitle("Projects").click();
  await check();
});
test("thread palette searches across projects and includes new threads", async ({
  page,
}) => {
  const dots = page.getByTitle("All threads");
  const search = page.getByRole("combobox", { name: "Search threads" });
  await page.locator("footer").getByTitle("Chat").click();
  await page.getByPlaceholder("Search projects").fill("Orbit");
  await dots.click();
  await expect(search).toBeFocused();
  await expect(page.locator("#threadList").getByRole("option")).toHaveCount(10);
  await search.fill("sky-relay");
  await search.press("ArrowDown");
  await search.press("Enter");
  await expect(page.locator(".chatHead")).toContainText("Test the relay");
  await expect(page.locator(".top .active")).toContainText("main.go");
  await page.getByTitle("New thread", { exact: true }).click();
  await dots.click();
  await expect(page.locator("#threadList").getByRole("option")).toHaveCount(11);
  await page.getByRole("option", { name: /Rank the brightest/ }).click();
  await expect(page.locator(".chatHead")).toContainText("Rank the brightest");
  await dots.click();
  await search.fill("no match here");
  await expect(page.getByText("No matching threads")).toBeVisible();
  await search.press("Escape");
  await expect(page.getByRole("dialog")).toBeHidden();
  await dots.click();
  await page.mouse.click(10, 300);
  await expect(page.getByRole("dialog")).toBeHidden();
});
test("dotNet API opens paused and supports inspecting and stepping", async ({
  page,
}) => {
  await page
    .locator(".project")
    .filter({ hasText: "Orbit.dotNet.Api" })
    .click();
  await expect(page.locator(".statement")).toContainText("WriteLine");
  await expect(page.locator(".debugPanel")).toContainText("La Palma");
  await page.getByText("Watch", { exact: true }).click();
  await page.getByPlaceholder("Add watch expression").fill("count");
  await page.getByPlaceholder("Add watch expression").press("Enter");
  await expect(page.locator(".variable").last()).toContainText("count");
  await page.getByText("Call Stack", { exact: true }).click();
  await page.getByTitle("Step over").click();
  await expect(page.locator(".statement")).toContainText("return Results");
  await page.getByTitle("Continue", { exact: true }).click();
  await expect(page.locator(".statement")).toHaveCount(0);
  await page.getByTitle("Pause", { exact: true }).click();
  await page.getByTitle("Stop debugging").click();
  await expect(page.locator(".debugPanel")).toHaveCount(0);
  await page.getByTitle("Debug", { exact: true }).click();
  await expect(page.locator(".debugPanel")).toContainText(
    "Paused at breakpoint",
  );
});
test("phone opens the API directly in the debugger", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.locator("footer").getByTitle("Projects").click();
  await page.locator(".project").first().click();
  await expect(page.locator(".debugPanel")).toBeVisible();
});
