import { readFileSync } from "node:fs";
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

const previewPath = "/__dev/orklorePreview.html";

// Serve the standalone fixture unchanged. Vite's HTML transforms would inject an HMR client.
const orklorePreview = {
  name: "orklore-preview",
  configureServer(server) {
    const page = readFileSync(new URL("./tests/fixtures/orklorePreview.html", import.meta.url));
    server.middlewares.use((request, response, next) => {
      if (request.url !== previewPath || request.method !== "GET") return next();
      response.setHeader("Content-Type", "text/html; charset=utf-8");
      response.setHeader("Cache-Control", "no-store");
      response.end(page);
    });
  },
};

export default defineConfig(({ command, mode, isPreview }) => {
  const development = command === "serve" && mode === "development" && !isPreview;
  // Vite honors an inherited NODE_ENV even for a production-mode build.
  if (command === "build" && mode === "production") {
    process.env.NODE_ENV = "production";
  }

  return {
    plugins: [react(), development && orklorePreview],
    define: { __ORKLORE_PREVIEW_URL__: JSON.stringify(development && previewPath) },
    base: "./",
    build: {
      outDir: "dist",
      emptyOutDir: true,
      rolldownOptions: {
        output: {
          codeSplitting: {
            groups: [
              { name: "react", test: /node_modules[\\/](?:react|react-dom|scheduler)[\\/]/ },
              { name: "terminal", test: /node_modules[\\/]@xterm[\\/](?:xterm|addon-fit)[\\/]/ },
              { name: "terminal-webgl", test: /node_modules[\\/]@xterm[\\/]addon-webgl[\\/]/ },
              { name: "markdown", test: /node_modules[\\/](?:react-markdown|remark-gfm)[\\/]/ },
              { name: "settings", test: /[\\/]src[\\/]components[\\/]SettingsModal\.tsx$/ },
            ],
          },
        },
      },
    },
  };
});
