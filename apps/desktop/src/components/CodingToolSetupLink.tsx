import { ExternalLink } from "lucide-react";

export default function CodingToolSetupLink() {
  return (
    <a
      className="coding-tool-setup-link"
      href="https://rambolarsen.github.io/orkworks/docs/user/coding-tools.html#before-your-first-session"
      target="_blank"
      rel="noreferrer"
      aria-label="Install a coding tool (opens setup guide in browser)"
    >
      Install a coding tool <ExternalLink size={12} aria-hidden="true" />
    </a>
  );
}
