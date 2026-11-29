import { test, expect, type Page } from "@playwright/test";

/**
 * End-to-end flows against a running stack (`bun run dev`): sign-up, workspace provisioning,
 * block editing with persistence, two-client realtime sync, databases and search.
 */
const unique = () => Math.random().toString(36).slice(2, 8);

const signUp = async (page: Page) => {
  const email = `e2e-${unique()}@test.leyra`;
  await page.goto("/login");
  await page.getByRole("tab", { name: "Sign up" }).click();
  await page.getByLabel("Name").fill("E2E User");
  await page.getByLabel("Email").fill(email);
  await page.getByLabel("Password").fill("e2e-password-123");
  await page.getByRole("button", { name: "Create account" }).click();
  await page.waitForURL((url) => url.pathname === "/" || url.pathname.startsWith("/w/"));
  return email;
};

const createWorkspace = async (page: Page, name: string) => {
  await page.getByLabel("Workspace name").fill(name);
  await page.getByRole("button", { name: "Create" }).click();
  await page.waitForURL(/\/w\/[^/]+\/p\//);
};

test("home page redirects anonymous users to sign in", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Sign in to Leyra" })).toBeVisible();
});

test("sign up, provision a workspace, edit a page and persist it", async ({ page }) => {
  await signUp(page);
  await createWorkspace(page, `E2E ${unique()}`);
  await expect(page.getByLabel("Page title")).toHaveValue("Getting started");
  await expect(page.locator(".block-text").first()).toContainText("Welcome to");

  // New page from the sidebar
  const before = page.url();
  await page.getByRole("button", { name: "New page", exact: true }).click();
  await page.waitForURL((url) => url.href !== before && url.pathname.includes("/p/"));
  await expect(page.locator(".editor .block-text").first()).toBeVisible();
  await page.getByLabel("Page title").fill("E2E notes");
  await page.keyboard.press("Enter");
  await expect(page.locator(".editor .block-text").first()).toBeFocused();
  await page.keyboard.type("# Heading from e2e");
  await page.keyboard.press("Enter");
  await page.keyboard.type("- first bullet");
  await page.keyboard.press("Enter");
  await page.keyboard.type("second bullet");
  await expect(page.locator(".type-heading .block-text")).toHaveText("Heading from e2e");
  await expect(page.locator(".type-bulleted_list")).toHaveCount(2);
  await expect(page.getByTestId("sync-status")).toContainText("Live");

  await page.waitForTimeout(800);
  await page.reload();
  await expect(page.locator(".type-bulleted_list .block-text").nth(1)).toHaveText("second bullet");
  await expect(page.getByRole("link", { name: /E2E notes/ })).toBeVisible();
});

test("edits sync live between two sessions of the same page", async ({ browser }) => {
  const context = await browser.newContext();
  const a = await context.newPage();
  await signUp(a);
  await createWorkspace(a, `Live ${unique()}`);
  const url = a.url();
  const b = await context.newPage();
  await b.goto(url);
  await expect(b.getByTestId("sync-status")).toContainText("Live");
  await expect(a.getByTestId("sync-status")).toContainText("Live");

  const firstBlock = a.locator(".block-text").first();
  await firstBlock.click();
  await a.keyboard.press("End");
  await a.keyboard.type(" — typed in A");
  await expect(b.locator(".block-text").first()).toContainText("typed in A");
  await context.close();
});

test("databases: create, add a property and an entry", async ({ page }) => {
  await signUp(page);
  await createWorkspace(page, `DB ${unique()}`);
  page.once("dialog", (dialog) => dialog.accept("Projects"));
  await page.getByRole("button", { name: "New database" }).click();
  await page.waitForURL(/\/db\//);
  await expect(page.getByLabel("Database name")).toHaveValue("Projects");

  await page.getByRole("button", { name: "Add property" }).click();
  await page.getByLabel("Property name").fill("Budget");
  await page.getByLabel("Property type").selectOption("number");
  await page.getByRole("button", { name: "Add property" }).last().click();
  await expect(page.getByRole("button", { name: /Budget/ })).toBeVisible();

  await page.getByRole("button", { name: "New", exact: true }).click();
  await page.getByLabel("Entry name").fill("Launch");
  await page.getByLabel("Entry name").press("Tab");
  await page.getByRole("button", { name: "Close" }).click();
  await expect(page.getByRole("button", { name: "Launch" })).toBeVisible();
});

test("search finds page content", async ({ page }) => {
  await signUp(page);
  await createWorkspace(page, `Search ${unique()}`);
  const token = `zebra${unique()}`;
  await page.locator(".block-text").first().click();
  await page.keyboard.press("End");
  await page.keyboard.type(` ${token}`);
  await page.waitForTimeout(6500); // idle snapshot (3s) + index debounce (2s)
  await page.locator(".nav-item", { hasText: "Search" }).click();
  await page.getByPlaceholder("Search pages and databases…").fill(token);
  await expect(page.getByRole("option", { name: /Getting started/ })).toBeVisible({ timeout: 10_000 });
});

test("plugins: install the sandboxed example and run it", async ({ page }) => {
  await signUp(page);
  await createWorkspace(page, `Plugins ${unique()}`);
  const workspaceUrl = page.url().replace(/\/p\/.*$/, "");
  await page.goto(`${workspaceUrl}/settings?tab=plugins`);
  await page.getByRole("button", { name: "Install example plugin" }).click();
  await expect(page.getByText("Hello plugin", { exact: true })).toBeVisible();
  await page.getByRole("button", { name: "Dry run" }).click();
  await expect(page.getByText("Hello from the Leyra sandbox")).toBeVisible();
  await expect(page.getByText(/dry-run/)).toBeVisible();
  await page.getByRole("button", { name: "Run", exact: true }).click();
  await expect(page.getByText(/applied/)).toBeVisible();
  await expect(page.getByRole("link", { name: /Created by a sandboxed plugin/ })).toBeVisible();
});
