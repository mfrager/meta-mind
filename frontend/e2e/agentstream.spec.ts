import { expect, test } from "@playwright/test";

test("a mock coordinated run shows the transcript, full prompt, response, and terminal event", async ({
  page,
}) => {
  await page.goto("/chat/s-demo");

  await page.getByLabel("Message").fill("Please set the topic to incident");
  await page.getByRole("button", { name: "Send" }).click();

  const transcript = page.getByRole("log", { name: "Transcript" });
  // The user bubble comes from run.started, the assistant bubble from run.completed.
  await expect(
    transcript.getByText("Please set the topic to incident"),
  ).toBeVisible();
  await expect(
    transcript.getByText("The topic is now incident."),
  ).toBeVisible();

  // A prompt loaded by reference hides its full text until the row is expanded.
  const promptRow = page
    .locator('[data-dock-row][data-event-type="llm.prompt"]')
    .first();
  await expect(promptRow.locator("[data-prompt-view]")).toHaveCount(0);
  await promptRow.getByRole("button").first().click();
  await expect(promptRow.locator("[data-prompt-view]")).toHaveAttribute(
    "data-prompt-source",
    "reference",
  );
  await expect(promptRow.locator("[data-prompt-text]")).toContainText(
    "You are Metamind. FULL SYSTEM PROMPT for agent loop.",
  );

  const runCall = page
    .locator('[data-dock-row][data-event-type="llm.request"]')
    .first();
  await runCall.getByRole("button").first().click();

  const viewer = page.locator("[data-call-viewer]");
  await expect(
    viewer.getByText("You are Metamind. FULL SYSTEM PROMPT for agent loop."),
  ).toBeVisible();
  await expect(viewer.getByText(/\[STATE\]/)).toBeVisible();
  // The request viewer is prompt-only: no tabs.
  await expect(viewer.getByRole("tab")).toHaveCount(0);

  // The response lives on the llm.response row, not in the request viewer.
  const responseRow = page
    .locator('[data-dock-row][data-event-type="llm.response"]')
    .first();
  await responseRow.getByRole("button").first().click();
  await expect(
    page.locator("[data-call-response]").getByText("Setting the topic."),
  ).toBeVisible();

  // The same rows come back from the persisted snapshot after a reload.
  await page.reload();
  await expect(
    transcript.getByText("The topic is now incident."),
  ).toBeVisible();
  await expect(
    page.locator('[data-dock-row][data-event-type="run.completed"]'),
  ).toBeVisible();
  await expect(
    page.locator("[data-dock-row][data-tool-result-seq]"),
  ).toBeVisible();
});
