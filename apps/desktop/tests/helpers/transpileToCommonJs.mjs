import { transformSync } from "esbuild";

/**
 * Compiles one TypeScript snippet to CommonJS so a test can evaluate it. Types are
 * removed, not checked. `jsx` is "none", "classic" (React.createElement) or "automatic".
 */
export function transpileToCommonJs(source, { jsx = "none" } = {}) {
  return transformSync(source, {
    loader: jsx === "none" ? "ts" : "tsx",
    format: "cjs",
    target: "es2022",
    jsx: jsx === "automatic" ? "automatic" : "transform",
  }).code;
}
