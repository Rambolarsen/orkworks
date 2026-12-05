import { spawn } from "child_process";
import { createServer } from "vite";
import { resolve } from "path";
import { createViteServerOptions, electronDevExitDiagnostic, electronSpawnConfig } from "./devConfig.mjs";

import { prepareMacDevBundle } from "./macDevBundle.mjs";

const root = resolve(import.meta.dirname, "..");

async function main() {
  const executable = prepareMacDevBundle(root);
  const server = await createServer(createViteServerOptions(root));

  await server.listen();

  const urls = server.resolvedUrls;
  const url = urls?.local?.[0] ?? "http://localhost:5173";
  console.log(`[dev] vite dev server at ${url}`);

  const electronConfig = electronSpawnConfig(root, url, executable);
  const electron = spawn(electronConfig.command, electronConfig.args, electronConfig.options);

  electron.on("exit", (code) => {
    const diagnostic = electronDevExitDiagnostic(code);
    server.close();
    if (diagnostic) {
      // Windows console writes may complete asynchronously.
      process.stderr.write(diagnostic + "\n", () => process.exit(code));
      return;
    }
    process.exit(code ?? 0);
  });
}

main();
