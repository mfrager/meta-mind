import { expect, test } from "@playwright/test";

test("a primitive run shows one card, rows flip in place, detail shows request", async ({
  page,
}) => {
  await page.goto("/chat/s-demo");

  await page.getByLabel("Message").fill("Please set the topic to incident");
  await page.getByRole("button", { name: "Send" }).click();

  const transcript = page.getByRole("log", { name: "Transcript" });
  await expect(
    transcript.getByText("Please set the topic to incident"),
  ).toBeVisible();
  await expect(
    transcript.getByText("The topic is now incident."),
  ).toBeVisible();

  // Exactly one visualizer card for the mock graph.
  const card = transcript.locator('[data-item="primitive-process"]');
  await expect(card).toHaveCount(1);
  await expect(card).toHaveAttribute("data-graph", "g-demo");

  // Both rows completed in place: same DOM row flips running -> done.
  const rowA = card.locator('[data-row="a"]');
  const rowB = card.locator('[data-row="b"]');
  await expect(rowA).toContainText("Done");
  await expect(rowB).toContainText("Done");
  await expect(card.locator("[data-row]")).toHaveCount(2);

  // Clicking a graph node highlights the row and shows the request text.
  await card.locator('[data-node="b"]').click();
  await expect(card.locator('[data-row="b"]')).toHaveAttribute(
    "aria-selected",
    "true",
  );
  await expect(card.locator("[data-request-text]")).toContainText(
    "summarize the incident timeline",
  );

  // Clicking an edge shows channel detail.
  await card.locator('[data-edge="a→b"]').click();
  await expect(card.locator("[data-edge-detail]")).toContainText("result");

  // Esc clears back to the hint.
  await page.keyboard.press("Escape");
  await expect(
    card.getByText("Select a node or edge for execution detail."),
  ).toBeVisible();

  // Reload replays the persisted snapshot: same card, same rows, no dupes.
  await page.reload();
  const reloaded = page
    .getByRole("log", { name: "Transcript" })
    .locator('[data-item="primitive-process"]');
  await expect(reloaded).toHaveCount(1);
  await expect(reloaded.locator("[data-row]")).toHaveCount(2);
});
