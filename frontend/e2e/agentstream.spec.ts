import { expect, test } from "@playwright/test";

test("a mock coordinated run shows the transcript, full prompt, tools, and terminal event", async ({ page }) => {
  await page.goto("/chat/s-demo");

  await page.getByLabel("Message").fill("Please set the topic to incident");
  await page.getByRole("button", { name: "Send" }).click();

  const transcript = page.getByRole("log", { name: "Transcript" });
  // The user bubble comes from run.started, the assistant bubble from run.completed.
  await expect(transcript.getByText("Please set the topic to incident")).toBeVisible();
  await expect(transcript.getByText("The topic is now incident.")).toBeVisible();

  // A prompt loaded by reference hides its full text until the row is expanded.
  const promptRow = page.locator('[data-dock-row][data-event-type="llm.prompt"]').first();
  await expect(promptRow.locator("[data-prompt-view]")).toHaveCount(0);
  await promptRow.getByRole("button").first().click();
  await expect(promptRow.locator("[data-prompt-view]")).toHaveAttribute("data-prompt-source", "reference");
  await expect(promptRow.locator("[data-prompt-text]")).toContainText("You are Metamind. FULL SYSTEM PROMPT for agent loop.");

  const runCall = page.locator('[data-dock-row][data-event-type="llm.request"]').nth(1);
  await runCall.getByRole("button").first().click();

  const viewer = page.locator("[data-call-viewer]");
  await expect(viewer.getByText("You are Metamind. FULL SYSTEM PROMPT for agent loop.")).toBeVisible();
  await expect(viewer.getByText(/\[STATE\]/)).toBeVisible();

  await viewer.getByRole("tab", { name: "Tools" }).click();
  const offered = viewer.locator("[data-viewer-tools]");
  await expect(offered.getByText("bash")).toBeVisible();
  await expect(offered.getByText("Run a shell command in the virtual environment.")).toBeVisible();

  await viewer.getByRole("tab", { name: "Response" }).click();
  await expect(viewer.locator("[data-viewer-response]").getByText("Setting the topic.")).toBeVisible();

  await viewer.getByRole("tab", { name: "Internals" }).click();
  await expect(viewer.locator("[data-viewer-internals]").getByText(/process-hash/)).toBeVisible();
  await expect(viewer.locator("[data-viewer-internals]").getByText(/agent-loop/)).toBeVisible();

  // The same rows come back from the persisted snapshot after a reload.
  await page.reload();
  await expect(transcript.getByText("The topic is now incident.")).toBeVisible();
  await expect(page.locator('[data-dock-row][data-event-type="run.completed"]')).toBeVisible();
  await expect(page.locator('[data-dock-row][data-event-type="run.tool_result"]')).toBeVisible();
});
