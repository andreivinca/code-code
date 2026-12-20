import { expect, test } from "@playwright/test";
import { readFile } from "node:fs/promises";

test("Orbit SQL loads on demand and browses tables in separate tabs", async ({
  page,
}) => {
  const workers: string[] = [];
  page.on("worker", (worker) => workers.push(worker.url()));
  await page.goto("/demo.html?chat");
  const project = page.locator(".project").filter({ hasText: "Orbit SQL" });
  await expect(project).toBeVisible();
  expect(workers).toHaveLength(0);
  await project.click();

  const databases = page.getByRole("region", { name: "Databases" });
  const grid = page.getByRole("table", { name: "Query results" });
  await expect(grid).toContainText("La Palma", { timeout: 15000 });
  expect(workers).toHaveLength(1);
  await expect(grid.locator("tbody tr").first().locator("td")).toHaveText([
    "La Palma",
    "3",
    "84",
  ]);
  await expect(page.getByLabel("Terminal command")).toHaveCount(0);
  await databases.getByTitle("Columns of stations").click();
  await expect(databases).toContainText("elevation_m");
  await databases.getByPlaceholder("Search databases").fill("stations");
  await expect(databases).not.toContainText("public.targets");
  await databases
    .getByTitle("Select Top 1000 Rows from public.stations")
    .click();
  await expect(page.getByLabel("SQL editor")).toHaveValue(
    /FROM public\."stations"/,
  );
  await expect(grid).toContainText("4205");
  await page.getByTitle("Stations.sql", { exact: true }).click();
  await expect(grid).toContainText("sessions");
  await expect(page.getByLabel("SQL editor")).toHaveValue(/GROUP BY/);
});

test("run selected SQL, switch result sets and recover from a query error", async ({
  page,
}) => {
  await page.goto("/demo.html?sql");
  const editor = page.getByLabel("SQL editor");
  const grid = page.getByRole("table");
  await expect(grid).toBeVisible({ timeout: 15000 });
  await page.getByTitle("New Query", { exact: true }).click();
  await editor.fill(
    "SELECT 42 AS answer;\nSELECT COUNT(*) AS total FROM targets;",
  );
  await editor.press("Control+Home");
  await editor.press("Shift+End");
  await editor.press("Control+Enter");
  await expect(grid).toContainText("42");
  await expect(page.getByText("Results 2")).toHaveCount(0);
  await editor.press("End");
  await editor.press("F5");
  await page.getByRole("button", { name: "Results 2" }).click();
  await expect(grid.locator("td")).toHaveText("5");
  await page.getByRole("button", { name: "Messages" }).click();
  await expect(page.locator(".queryResults pre")).toContainText("SELECT");

  await editor.fill("SELECT * FROM missing_table;");
  await page.getByTitle("Run query (Ctrl+Enter or F5)").click();
  await expect(page.getByRole("alert")).toContainText("missing_table");
  await editor.fill(
    "CREATE TABLE notes (id int); INSERT INTO notes VALUES (17); SELECT * FROM notes;",
  );
  await editor.press("Control+Enter");
  await expect(grid.locator("td")).toHaveText("17");
  await expect(page.getByText("public.notes", { exact: true })).toBeVisible();
  await page.locator(".project").filter({ hasText: "Field Notes" }).click();
  await expect(page.getByLabel("Terminal command")).toBeVisible();
  await page.locator(".project").filter({ hasText: "Orbit SQL" }).click();
  await expect(editor).toHaveValue(/^CREATE TABLE notes/);
  await editor.fill("SELECT id + 1 AS next_id FROM notes;");
  await editor.press("Control+Enter");
  await expect(grid.locator("td")).toHaveText("18");
  await page.reload();
  await expect(grid).toContainText("La Palma", { timeout: 15000 });
  await expect(page.getByText("public.notes", { exact: true })).toHaveCount(0);
});

test("copy selected rows with headers and export the grid as CSV", async ({
  page,
  context,
}) => {
  await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  await page.goto("/demo.html?sql");
  const rows = page.getByRole("table").getByRole("button");
  await rows.first().click({ timeout: 15000 });
  await rows.nth(1).click({ modifiers: ["Shift"] });
  await page.getByTitle("Copy with headers").click();
  await expect(page.getByTitle("Copy with headers")).toHaveText("Copied");
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(
    "station\tsessions\tframes\nLa Palma\t3\t84\nAtacama\t2\t62",
  );
  const downloaded = page.waitForEvent("download");
  await page.getByTitle("Export CSV").click();
  const file = await downloaded;
  expect(file.suggestedFilename()).toBe("query-results.csv");
  expect(await readFile(await file.path(), "utf8")).toContain(
    '"Mauna Kea","1","36"',
  );
});

test("the SQL guide opens an interactive database on mobile", async ({
  page,
}) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto("/#sql");
  await expect(page.getByTitle("Open full demo")).toHaveAttribute(
    "href",
    /^\.\/demo\.html\?sql(&v=[a-f0-9]{12})?$/,
  );
  const demo = page.frameLocator("iframe");
  const grid = demo.getByRole("table");
  await expect(grid).toContainText("La Palma", { timeout: 15000 });
  await demo.getByTitle("Databases", { exact: true }).click();
  await demo.getByTitle("Select Top 1000 Rows from public.night_log").click();
  await expect(grid.locator("tbody tr")).toHaveCount(6);
  await expect(grid).toContainText("Vega");
  expect(
    await page.evaluate(() => document.documentElement.scrollWidth),
  ).toBeLessThanOrEqual(390);
});
