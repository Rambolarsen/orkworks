import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

export default defineConfig(({ command, mode }) => {
  // Vite honors an inherited NODE_ENV even for a production-mode build.
  if (command === "build" && mode === "production") {
    process.env.NODE_ENV = "production";
  }

  return {
    plugins: [react()],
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
