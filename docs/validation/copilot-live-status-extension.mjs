import { joinSession } from "@github/copilot-sdk/extension";
import { startDiagnostic } from "./copilot-live-status-observer.mjs";

// This inert fixture is not installed as an extension by the repository.
// The owner must explicitly stage and approve it in a disposable CLI session.
await startDiagnostic(joinSession, new URL("./receipt.ndjson", import.meta.url));