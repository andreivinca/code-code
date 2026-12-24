import { test, expect, type Page } from "@playwright/test";

async function expectDemo(page: Page, mode: string) {
  const link = page.getByTitle("Open full demo");
  const href = await link.getAttribute("href");
  const url = new URL(href!, page.url());
  expect(url.pathname).toBe("/demo.html");
  expect(url.searchParams.get("v")).toBe(
    process.env.GITHUB_SHA?.slice(0, 12) ?? null,
  );
  url.searchParams.delete("v");
  expect([...url.searchParams.keys()]).toEqual(mode ? [mode] : []);
  await expect(page.locator("iframe")).toHaveAttribute("src", href!);
}

test("home starts in Chat and switches to All panels, Debug and SQL", async ({
  page,
}) => {
  await page.goto("/");
  const demo = page.frameLocator("iframe");
  await expect(page.locator(".previewHead [aria-pressed]")).toHaveText([
    "Chat",
    "All panels",
    "Debug",
    "SQL",
  ]);
  await expect(
    page.getByRole("button", { name: "Chat", exact: true }),
  ).toHaveAttribute("aria-pressed", "true");
  await expectDemo(page, "chat");
  await expect(demo.getByRole("region")).toHaveCount(3);
  await demo.getByTitle("src/main.rs", { exact: true }).click();
  await expect(demo.getByLabel("Code editor")).toBeVisible();
  await page.getByTitle("Reset demo").click();
  await expect(demo.getByRole("region")).toHaveCount(3);
  await page.getByRole("button", { name: "All panels" }).click();
  await expectDemo(page, "");
  await expect(demo.getByRole("region")).toHaveCount(5);
  await expect(demo.getByRole("region", { name: "Lead" })).toBeVisible();
  await expect(demo.getByLabel("Terminal command")).toBeVisible();
  await expect(demo.getByLabel("Code editor")).toHaveValue(/brightest/);
  await page.getByRole("button", { name: "Debug", exact: true }).click();
  await expect(demo.locator(".debugPanel")).toContainText(
    "Paused at breakpoint",
  );
  await expect(demo.getByRole("region")).toHaveCount(4);
  await expect(demo.getByRole("region", { name: "Lead" })).toBeHidden();
  await expectDemo(page, "debug");
  await page.getByRole("button", { name: "SQL", exact: true }).click();
  await expectDemo(page, "sql");
  await expect(demo.getByLabel("SQL editor")).toHaveValue(/FROM stations/);
  await page.getByTitle("light theme").click();
  await page.reload();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
});
test("the Projects guide covers the commands in the demo menu", async ({
  page,
}) => {
  await page.goto("/#projects");
  await expectDemo(page, "");
  const demo = page.frameLocator("iframe");
  await demo.getByTitle("Add Project", { exact: true }).click();
  const commands = demo.getByRole("menuitem");
  await expect(commands).toHaveCount(4);
  for (const command of await commands.allTextContents()) {
    await expect(page.locator(".docs")).toContainText(
      command.replace(/\.\.\.$/, ""),
    );
  }
  await page.keyboard.press("Escape");
  await demo
    .locator(".project")
    .filter({ hasText: "Orbit.dotNet.Api" })
    .click();
  await expect(demo.locator(".debugPanel")).toContainText(
    "Paused at breakpoint",
  );
});
test("guides, keyboard search and shortcut filters", async ({ page }) => {
  await page.goto("/");
  await page.locator(".actions").getByText("Quick start").click();
  await expect(page.locator("h1")).toHaveText("Quick start");
  await page.keyboard.press("/");
  await page.getByPlaceholder("Search guides and shortcuts").fill("debugging");
  await page.keyboard.press("Enter");
  await expect(page.locator("h1")).toHaveText("Debugging");
  await page.getByText("Keyboard shortcuts", { exact: true }).click();
  await page.getByPlaceholder("Filter by key or action").fill("step over");
  await expect(page.locator(".keyRow")).toHaveText(["Step overF10"]);
  await page.getByPlaceholder("Filter by key or action").fill("go to lead");
  await expect(page.locator(".keyRow")).toHaveText(["Go to LeadAlt+M"]);
  await page.locator("nav").getByText("Troubleshooting").click();
  await page.locator("summary").first().click();
  await page.getByText("Read more →").first().click();
  await expect(page.locator("h1")).toHaveText("Projects & layout");
});
test("the MCP tools are found by search and filtered", async ({ page }) => {
  await page.goto("/#mcp");
  await expect(page.locator("h1")).toHaveText("MCP integration");
  await page.keyboard.press("/");
  await page
    .getByPlaceholder("Search guides and shortcuts")
    .fill("rename_symbol");
  await page.keyboard.press("Enter");
  await expect(page.locator("h1")).toHaveText("MCP tools");
  await page.getByPlaceholder("Filter by tool or action").fill("set break");
  await expect(page.locator(".toolRow code")).toHaveText(["set_breakpoints"]);
});
test("downloads remain available when the GitHub API is offline", async ({
  page,
}) => {
  await page.route("https://api.github.com/**", (route) => route.abort());
  await page.goto("/#download");
  await expect(page.locator(".build")).toHaveCount(6);
  await expect(
    page.locator(".build").filter({ hasText: "macOS" }),
  ).toHaveAttribute(
    "href",
    /releases\/download\/(v[\d.]+)\/code-code-\1-aarch64-macos\.tar\.gz$/,
  );
});
test("release links follow published assets only", async ({ page }) => {
  await page.route("https://api.github.com/**", (route) =>
    route.fulfill({
      json: {
        tag_name: "v1.2.3",
        assets: [{ name: "code-code-v1.2.3-x86_64-windows.msi" }],
      },
    }),
  );
  await page.goto("/#download");
  await expect(page.locator(".build")).toHaveCount(1);
  await expect(page.locator(".build")).toHaveAttribute(
    "href",
    /releases\/download\/v1.2.3\/code-code-v1.2.3-x86_64-windows.msi$/,
  );
});
test("mobile navigation, guide links and demo fit the viewport", async ({
  page,
}) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.route("https://api.github.com/**", (route) => route.abort());
  await page.goto("/");
  const demo = page.frameLocator("iframe");
  await expect(demo.getByRole("region", { name: "Chat" })).toBeVisible();
  await page.getByRole("button", { name: "All panels" }).click();
  await expect(demo.getByRole("region")).toHaveCount(5);
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(
    390,
  );
  const menu = page.getByRole("button", { name: "Navigation" });
  const nav = page.locator("nav");
  await menu.click();
  await expect(nav).toBeVisible();
  expect((await nav.boundingBox())!.x).toBe(0);
  await expect(nav.getByText("Troubleshooting")).toBeInViewport();
  await page.keyboard.press("Escape");
  await expect(nav).toBeHidden();
  await menu.click();
  await nav.getByText("Debugging").click();
  await expect(nav).toBeHidden();
  await expect(
    page.frameLocator("iframe").locator(".debugPanel"),
  ).toBeVisible();
  const topics = await page
    .locator("nav a")
    .evaluateAll((links) =>
      links.map((a) => [a.getAttribute("href"), a.textContent]),
    );
  for (const [hash, title] of topics) {
    await page.goto("/" + hash);
    if (hash !== "#overview")
      await expect(page.locator("h1")).toHaveText(title!);
    expect(
      await page.evaluate(() => document.documentElement.scrollWidth),
    ).toBe(390);
  }
});
test("the menu hugs the left edge and content centers in the remaining space", async ({
  page,
}) => {
  await page.route("https://api.github.com/**", (route) => route.abort());
  await page.goto("/");
  const sidebar = page.getByRole("complementary");
  const nav = sidebar.getByRole("navigation");
  const current = nav.locator('[aria-current="page"]');
  await expect(current).toHaveText("Overview");
  async function checkLayout() {
    const side = (await sidebar.boundingBox())!;
    const content = (await page.getByRole("main").boundingBox())!;
    const width = await page.evaluate(
      () => document.documentElement.clientWidth,
    );
    expect(side.x).toBe(0);
    const leftGap = content.x - side.width;
    const rightGap = width - content.x - content.width;
    expect(leftGap).toBeGreaterThanOrEqual(0);
    expect(leftGap).toBeCloseTo(rightGap);
    return leftGap;
  }
  await checkLayout();
  await nav.getByText("Download").click();
  await expect(page.locator("h1")).toHaveText("Download");
  await expect(current).toHaveText("Download");
  await page.locator(".brand a").click();
  await expect(current).toHaveText("Overview");
  await nav.getByText("Quick start").click();
  await expect(page.locator("h1")).toHaveText("Quick start");
  await expect(current).toHaveText("Quick start");
  await expect(
    page.frameLocator("iframe").locator(".debugPanel"),
  ).toBeAttached();
  await expect(page.locator("h1")).toBeInViewport();
  await page.setViewportSize({ width: 1920, height: 1080 });
  expect(await checkLayout()).toBeGreaterThan(0);
  const side = await sidebar.boundingBox();
  await page.locator("h1").hover();
  await page.mouse.wheel(0, 500);
  await expect(page.locator("h1")).not.toBeInViewport();
  await expect(current).toBeInViewport();
  expect(await sidebar.boundingBox()).toEqual(side);
  await page.setViewportSize({ width: 1024, height: 768 });
  expect(await checkLayout()).toBe(0);
});
