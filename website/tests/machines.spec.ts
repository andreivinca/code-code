import { expect, test } from "@playwright/test";

test("the crown opens the remote Lead and scopes Projects, search and the picker", async ({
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
  await projects.getByTitle("Choose project").click();
  await expect(page.locator(".popup.projects button")).toHaveText([
    "sky-relay",
  ]);
  await page.keyboard.press("Escape");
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
  await expect(page.locator(".project")).toHaveCount(4);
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
