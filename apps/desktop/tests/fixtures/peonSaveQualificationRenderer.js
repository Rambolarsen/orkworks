const capture = window.orkworks.peonCapture;
const status = document.querySelector("[role=status]");
const save = document.querySelector("#save");
const mode = new URLSearchParams(location.search).get("mode");
const target = {
  workspaceIdentity: "/synthetic-workspace", sessionId: "synthetic-session", createdAt: "2026-12-12T00:00:00Z",
};
const previewAvailable = () => capture.preview().then(() => true, () => false);

function result(result, previewAvailable) {
  console.log("PEON_SAVE_QUALIFICATION " + JSON.stringify({ result, previewAvailable }));
}

async function initialize() {
  if (mode === "replaced") return;
  if (mode === "restart") {
    await capture.select(target);
    result("restart", await previewAvailable());
    return;
  }
  if (mode === "custody") {
    await capture.select(target);
    if (!await capture.arm()) throw new Error("Capture fixture unavailable");
    const rows = JSON.parse(await capture.preview()).payload.preparedRows;
    if (rows.length !== 1 || rows[0] !== "synthetic native Save ☃") {
      throw new Error("Preview fixture packet mismatch");
    }
    status.textContent = rows[0];
    await capture.discard();
    status.textContent = "Discarded";
    result("discarded", await previewAvailable());
    return;
  }
  status.textContent = "Ready";
  save.disabled = false;
}

save.addEventListener("click", async () => {
  save.disabled = true;
  try {
    await capture.select(target);
    if (!await capture.arm() || !await previewAvailable()) throw new Error("Capture fixture unavailable");
    const outcome = await capture.save();
    status.textContent = outcome;
    result(outcome, await previewAvailable());
  } catch {
    status.textContent = "Qualification failed";
    result("failed", false);
  }
});

initialize().catch(() => result("failed", false));
