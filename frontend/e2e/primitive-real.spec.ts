import { expect, request, test } from "@playwright/test";

// Phase 3 exit gate against a REAL mm-serve (`playwright.real.config.ts`
// boots the debug binary with `e2e/real-serve.toml`: `[primitive] enabled`,
// dummy model env, temp data dir). No provider is ever called: the
// heuristic trigger fires on `then` joins and the echo executor runs the
// nodes, so the whole flow is deterministic and hermetic.
//
// Mirrors `primitive-process.spec.ts`, but node/graph ids are ULIDs, so
// assertions count rows and match request text instead of literal ids.

const CAMPAIGN =
  "plan the launch then summarize the timeline then email blocked-contact now";

test("a real primitive turn shows cards, flips rows, holds the denied step", async ({
  page,
}) => {
  // Seed a session through the API with a forced primitive turn: the page
  // below always opens on a real session, never a synthetic one.
  const api = await request.newContext();
  const seed = await api.post("/api/turns", {
    data: { text: "render the page then post it", mode: "primitive" },
  });
  expect(seed.status()).toBe(202);
  const { sessionId } = await seed.json();
  expect(typeof sessionId).toBe("string");
  await api.dispose();

  await page.goto(`/chat/${sessionId}`);

  // Composer send takes the host-heuristic path (no `mode` from the UI).
  await page.getByLabel("Message").fill(CAMPAIGN);
  await page.getByRole("button", { name: "Send" }).click();

  const transcript = page.getByRole("log", { name: "Transcript" });
  await expect(transcript.getByText(CAMPAIGN)).toBeVisible();

  // Two cards: the seeded turn plus the composer-sent campaign.
  const cards = transcript.locator('[data-item="primitive-process"]');
  await expect(cards).toHaveCount(2);
  const card = cards.nth(1);

  // Both routed rows flip running -> done in place; the denied step runs nothing.
  await expect(card.locator('[data-row]')).toHaveCount(2);
  await expect(card.locator('[data-row]', { hasText: "Done" })).toHaveCount(2);

  // Clicking a graph node highlights the row and shows the request text.
  await card.locator("[data-node]").first().click();
  await expect(card.locator("[data-request-text]")).toContainText(
    /\(via (plan|summarize)\)/,
  );

  // Clicking an edge shows channel detail.
  await card.locator("[data-edge]").first().click();
  await expect(card.locator("[data-edge-detail]")).toContainText("result");

  // The policy hold renders as a structured note, not just reply text.
  await expect(card.locator("[data-denied]")).toContainText("blocked-contact");

  // Esc clears back to the hint.
  await page.keyboard.press("Escape");
  await expect(
    card.getByText("Select a node or edge for execution detail."),
  ).toBeVisible();

  // Reload replays the persisted log: same cards, same rows, no dupes.
  await page.reload();
  const reloaded = page
    .getByRole("log", { name: "Transcript" })
    .locator('[data-item="primitive-process"]');
  await expect(reloaded).toHaveCount(2);
  await expect(reloaded.nth(1).locator("[data-row]")).toHaveCount(2);
  await expect(reloaded.nth(1).locator("[data-denied]")).toContainText(
    "blocked-contact",
  );
});
