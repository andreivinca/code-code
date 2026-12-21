import { expect, test } from "@playwright/test";

const projectActions = [
  "Open .net Solution...",
  "Open Folder...",
  "Add SQL Server...",
];

test("the Projects + menu shows the desktop actions without changing the demo", async ({
  page,
}) => {
  await page.goto("/demo.html?chat");
  const add = page.getByTitle("Add Project", { exact: true });
  const menu = page.getByRole("menu", { name: "Add Project" });
  const items = menu.getByRole("menuitem");
  await add.click();
  await expect(add).toHaveAttribute("aria-expanded", "true");
  await expect(items).toHaveText([
    ...projectActions,
    "Add Remote code-code Machine...",
  ]);
  await expect(menu.getByRole("separator")).toBeVisible();
  const trigger = (await add.boundingBox())!;
  const list = (await menu.boundingBox())!;
  expect(Math.abs(list.x - trigger.x)).toBeLessThan(3);
  expect(list.y).toBeGreaterThanOrEqual(trigger.y + trigger.height);
  for (const item of await items.all()) {
    await expect(item).toBeDisabled();
    await item.click({ force: true });
    await expect(menu).toBeVisible();
  }
  await expect(page.locator(".chatHead")).toContainText(
    "Rank the brightest stars",
  );
  await expect(page.getByRole("region")).toHaveCount(3);
  await add.click();
  await expect(menu).toBeHidden();
  await add.click();
  await page.mouse.click(10, 200);
  await expect(add).toHaveAttribute("aria-expanded", "false");
});

test("the crown opens the remote Lead and scopes Projects, search and the add menu", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1024, height: 768 });
  await page.goto("/demo.html?chat");
  const projects = page.getByRole("region", { name: "Projects" });
  const lead = page.getByRole("region", { name: "Lead" });
  const filter = projects.getByPlaceholder("Search projects");
  const crown = projects.getByTitle("Show Lead on ops@relay");
  await expect(lead).toBeHidden();
  await expect(projects.locator(".lucide-crown:visible")).toHaveCount(2);
  const width = (await projects.boundingBox())!.width;
  await projects.getByTitle("Toggle ops@relay").click();
  await expect(projects.getByText("sky-relay", { exact: true })).toBeHidden();
  await crown.click();
  await expect(lead).toBeVisible();
  expect((await projects.boundingBox())!.width).toBeCloseTo(width, 0);
  await expect(lead).toContainText("ops@relay");
  await expect(lead).toContainText("/home/ops");
  await expect(projects.locator(".projectsHead")).toHaveText("ops@relay");
  await expect(projects.locator(".machine")).toHaveCount(0);
  await expect(projects.locator(".projectName")).toHaveText(["sky-relay"]);
  await expect(page.locator(".chatHead")).toContainText(
    "Summarize incoming frames",
  );
  await expect(page.locator(".Explorer")).toContainText("main.go");
  await projects.getByTitle("Add Project").click();
  await expect(page.getByRole("menuitem")).toHaveText(projectActions);
  await page.keyboard.press("Escape");
  await expect(page.getByRole("menu")).toBeHidden();
  await filter.fill("Orbit");
  await expect(projects).toContainText("No projects match");
  await page.locator("footer").getByTitle("Lead").click();
  await projects.getByTitle("Back").click();
  await expect(lead).toBeHidden();
  await expect(filter).toHaveValue("");
  await expect(projects.locator(".projectsHead")).toHaveText("Projects");
  await expect(crown).toBeVisible();
  await expect(projects.getByTitle("Toggle ops@relay")).toHaveAttribute(
    "aria-expanded",
    "false",
  );
});

test("Back keeps the active project and restores independent Lead conversations", async ({
  page,
}) => {
  await page.goto("/demo.html");
  const lead = page.getByRole("region", { name: "Lead" });
  const back = page.getByTitle("Back", { exact: true });
  const prompt = lead.getByRole("textbox");
  await lead.getByTitle("New Lead thread").click();
  await prompt.fill("My local task");
  await prompt.press("Enter");
  await page.getByTitle("Show Lead on dev@observatory").click();
  await expect(lead).not.toContainText("My local task");
  await expect(lead).toContainText("/home/dev");
  await expect(page.locator(".project.selected .projectName")).toHaveText([
    "starlight",
  ]);
  await prompt.fill("My observatory task");
  await prompt.press("Enter");
  await prompt.fill("Draft for the observatory");
  await page.getByTitle("src/main.rs", { exact: true }).click();
  await back.click();
  await expect(lead).toBeVisible();
  await expect(lead).toContainText("My local task");
  await expect(prompt).toHaveValue("");
  await expect(page.locator(".project")).toHaveCount(5);
  await expect(page.locator(".top .active")).toContainText("main.rs");
  await page.getByTitle("Show Lead on ops@relay").click();
  await expect(lead).not.toContainText("My observatory task");
  await expect(page.locator(".top .active")).toContainText("main.go");
  await back.click();
  await page.getByTitle("Show Lead on dev@observatory").click();
  await expect(lead).toContainText("My observatory task");
  await expect(prompt).toHaveValue("Draft for the observatory");
  await expect(page.locator(".top .active")).toContainText("main.rs");
});

test("on phones the crown opens Lead and Projects has a way back", async ({
  page,
}) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto("/demo.html?chat");
  const projects = page.locator("footer").getByTitle("Projects");
  await projects.click();
  const menu = page.getByRole("menu", { name: "Add Project" });
  await page.getByTitle("Add Project", { exact: true }).click();
  await expect(menu.getByRole("menuitem")).toHaveCount(4);
  const box = (await menu.boundingBox())!;
  expect(box.x + box.width).toBeLessThanOrEqual(390);
  await page.keyboard.press("Escape");
  await page.getByTitle("Open project on dev@observatory").click();
  await expect(menu.getByRole("menuitem")).toHaveText(projectActions);
  await expect(menu.getByRole("separator")).toHaveCount(0);
  await page.keyboard.press("Escape");
  await page.getByTitle("Show Lead on dev@observatory").click();
  await expect(page.getByRole("region", { name: "Lead" })).toBeVisible();
  await projects.click();
  await expect(page.locator(".Projects .projectName")).toHaveText([
    "starlight",
  ]);
  await page.getByTitle("Back", { exact: true }).click();
  await expect(page.locator(".machine")).toHaveCount(2);
  await expect(page.getByRole("region")).toHaveCount(1);
});
