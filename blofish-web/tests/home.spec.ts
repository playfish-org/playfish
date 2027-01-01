// web/tests/home.spec.ts
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Playwright tests of Blofish's own page: sign-in, the way to Playfish, and Playfish's key.

import { expect, test, type Page } from "@playwright/test";

/*
 * People use Blofish through Playfish. Blofish's own page is sign-in (no Plex), then a link to
 * Playfish; admins also say where Playfish is and make its service key. Against the mock's
 * sample data: blofish / eyes (admin), hera / peacock (user).
 */

async function signIn(page: Page, username: string, password: string) {
  await page.goto("/");
  await page.getByLabel("Username").fill(username);
  await page.getByLabel("Password", { exact: true }).fill(password);
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page.getByRole("heading", { name: "Blofish works behind Playfish" })).toBeVisible();
}

test("signing in: no Plex, and a user gets the link to Playfish and nothing else", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Sign in" })).toBeVisible();
  await expect(page.getByText(/Plex/)).toHaveCount(0);
  await signIn(page, "hera", "peacock");
  await expect(page.getByRole("link", { name: "Open Playfish" })).toHaveAttribute("href", "http://localhost:5174");
  await expect(page.getByText("API keys")).toHaveCount(0);
  await expect(page.getByLabel("Playfish's address")).toHaveCount(0);
  // The pages that moved to Playfish aren't here: any address is this page.
  await page.goto("/settings/general");
  await expect(page.getByRole("heading", { name: "Blofish works behind Playfish" })).toBeVisible();
  // Signing out goes back to signing in.
  await page.getByRole("button", { name: "Sign out" }).click();
  await expect(page.getByRole("heading", { name: "Sign in" })).toBeVisible();
});

test("an admin: says where Playfish is, and makes Playfish's service key", async ({ page }) => {
  await signIn(page, "blofish", "eyes");
  // Where Playfish is: saved, and the link follows.
  const address = page.getByLabel("Playfish's address");
  await address.fill("http://nas:7980");
  await page.getByRole("button", { name: "Save" }).click();
  await expect(page.getByRole("link", { name: "Open Playfish" })).toHaveAttribute("href", "http://nas:7980");
  // Playfish's key: a service key unless chosen otherwise, shown once.
  await page.getByRole("button", { name: "New key" }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog.getByLabel("Kind")).toHaveValue("service");
  await dialog.getByRole("button", { name: "Create key" }).click();
  await expect(dialog.getByText("Copy it now")).toBeVisible();
  await expect(dialog.locator("input[readonly]")).toHaveValue(/^bfk_[0-9a-f]{64}$/);
  await dialog.getByRole("button", { name: "Done" }).click();
  await expect(page.locator("table").getByText("service")).toHaveCount(2);
  // (Back as it was, for the other tests.)
  await address.fill("http://localhost:5174");
  await page.getByRole("button", { name: "Save" }).click();
  await expect(page.getByRole("link", { name: "Open Playfish" })).toHaveAttribute("href", "http://localhost:5174");
});
