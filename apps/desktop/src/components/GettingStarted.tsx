import { ExternalLink } from "lucide-react";
import { VOCAB } from "../labels";

export default function GettingStarted({ titleId }: { titleId: string }) {
  return (
    <section className="getting-started" aria-labelledby={titleId}>
      <h1 id={titleId}>Getting Started</h1>
      <p>OrkWorks keeps your coding sessions together by project.</p>
      <ol>
        <li>
          <a
            href="https://rambolarsen.github.io/orkworks/docs/user/coding-tools.html#before-your-first-session"
            target="_blank"
            rel="noreferrer"
            aria-label="Install a coding tool (opens setup guide in browser)"
          >
            Install a coding tool <ExternalLink size={12} aria-hidden="true" />
          </a>{" "}
          and sign in. Try it in your terminal.
        </li>
        <li>Open your project folder as a <strong>workspace</strong>.</li>
        <li>In <strong>{VOCAB.newSession}</strong>, choose your coding tool.</li>
        <li>Describe your task and select <strong>Start session</strong>.</li>
      </ol>
    </section>
  );
}
