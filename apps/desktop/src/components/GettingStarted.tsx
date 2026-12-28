import CodingToolSetupLink from "./CodingToolSetupLink";
import { VOCAB } from "../labels";

export default function GettingStarted({ titleId }: { titleId: string }) {
  return (
    <section className="getting-started" aria-labelledby={titleId}>
      <h1 id={titleId}>Getting Started</h1>
      <p>OrkWorks keeps your coding sessions together by project.</p>
      <ol>
        <li>
          <CodingToolSetupLink /> and sign in. Try it in your terminal.
        </li>
        <li>Open your project folder as a <strong>workspace</strong>.</li>
        <li>In <strong>{VOCAB.newSession}</strong>, choose your coding tool.</li>
        <li>Describe your task and select <strong>Start session</strong>.</li>
      </ol>
    </section>
  );
}
