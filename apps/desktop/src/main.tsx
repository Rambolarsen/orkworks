import ReactDOM from "react-dom/client";
import App from "./App";
import ErrorBoundary from "./components/ErrorBoundary";
import { applyAppearance, DEFAULT_APPEARANCE_SETTINGS } from "./theme";
import "./styles/tokens.css";
import "./App.css";

document.documentElement.dataset.platform = window.orkworks.platform;
const initialAppearance = window.orkworks.getInitialAppearance?.() ?? {
  ...DEFAULT_APPEARANCE_SETTINGS,
  resolvedTheme: "dark" as const,
};
applyAppearance(initialAppearance);
ReactDOM.createRoot(document.getElementById("root")!, {
  // React otherwise logs the raw error even when ErrorBoundary handles it.
  onCaughtError: () => console.error("[ErrorBoundary] caught render exception"),
}).render(
  <ErrorBoundary>
    <App />
  </ErrorBoundary>,
);
