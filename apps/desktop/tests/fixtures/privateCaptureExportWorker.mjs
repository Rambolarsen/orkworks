// Synthetic subprocess, not the native writer. Validates the private-pipe
// client protocol independently, with content-free fixed markers only.
import { resolve } from "node:path";
const [scenario] = process.argv.slice(2);
const expectedPath = resolve("synthetic owner capture.json");
const expectedPacket = '{ "synthetic": "exact bytes ☃" }\n';
let phase = "path";
let input = Buffer.alloc(0);
function response(marker) { process.stdout.write(marker); }
function parse() {
  while (phase === "path" || phase === "packet") {
    if (input.length < 4) return;
    const length = input.readUInt32BE(0);
    if (length === 0 || length > 65536) { response("F"); phase = "stopped"; return; }
    if (input.length < length + 4) return;
    const frame = input.subarray(4, length + 4);
    input = input.subarray(length + 4);
    if (phase === "path") {
      if (!frame.equals(Buffer.from(expectedPath))) { response("F"); phase = "stopped"; return; }
      if (scenario === "silent") { phase = "stopped"; return; }
      if (scenario === "invalid") { response("NOT-CONTROL"); phase = "stopped"; return; }
      if (scenario === "refused") { response("F"); phase = "stopped"; return; }
      phase = "packet";
      response(scenario === "legacy" ? "P" : "Q");
    } else {
      if (!frame.equals(Buffer.from(expectedPacket))) { response("F"); phase = "stopped"; return; }
      phase = "commit";
      if (scenario !== "stage-wait") response("R");
    }
  }
}
process.stdin.on("data", chunk => {
  input = Buffer.concat([input, chunk]);
  parse();
});
process.stdin.on("end", () => {
  if (phase !== "commit" || !input.equals(Buffer.from("C"))) return;
  if (scenario === "lost") return;
  if (scenario === "postcommit-silent") { setTimeout(() => {}, 1500); return; }
  if (scenario === "trailing") { response("SX"); return; }
  if (scenario === "bad-exit") { response("S"); process.exitCode = 1; return; }
  if (scenario === "late") { setTimeout(() => response("S"), 100); return; }
  response("S");
});
