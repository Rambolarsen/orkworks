import { useEffect, useState } from "react";
import Button from "./Button";
import Toggle from "./Toggle";

type Preference = Awaited<ReturnType<typeof window.orkworks.workspaceInterest>>;

export default function WorkspaceInterest({ workspace }: Readonly<{ workspace: string | null }>) {
  const [choice, setChoice] = useState<Preference | null>(null);
  const [status, setStatus] = useState<"loading" | "ready" | "unavailable" | "saving" | "failed" | "saved">("loading");
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    if (!workspace) return;
    let current = true;
    setStatus("loading");
    window.orkworks.workspaceInterest(workspace).then(value => {
      if (!current) return;
      setChoice(value);
      setStatus("ready");
    }, () => { if (current) setStatus("unavailable"); });
    return () => { current = false; };
  }, [workspace, attempt]);

  async function toggle() {
    if (!workspace || !choice || status === "saving") return;
    setStatus("saving");
    try {
      setChoice(await window.orkworks.workspaceInterest(workspace, {
        binding: choice.binding, interested: !choice.interested,
      }));
      setStatus("saved");
    } catch {
      setStatus("failed");
    }
  }

  return (
    <div className="settings-section">
      <h3>Help improve OrkWorks</h3>
      {!workspace ? <p className="settings-section-copy">Open a Git workspace to set your preference.</p> : (
        <>
          <p className="settings-section-copy" style={{ overflowWrap: "anywhere" }}>
            Workspace · <bdi>{workspace}</bdi>
          </p>
          <p className="settings-section-copy">
            OrkLore aims to learn which repository changes help coding agents pass project checks.
          </p>
          <Toggle label="I’m interested in sharing verification results" describedById="interest-details"
            checked={choice?.interested ?? false} disabled={!choice || status === "saving"} onChange={() => void toggle()} />
          <p className="settings-section-copy" id="interest-details">
            This saves your preference on this device only. No data is collected or sent.
            We’ll ask for your permission before sharing starts.
          </p>
          {status === "unavailable" && <div role="alert">
            Couldn’t load the preference. Check that this workspace is a Git checkout.{" "}
            <Button size="sm" onClick={() => setAttempt(value => value + 1)}>Retry</Button>
          </div>}
          {status === "failed" && <p role="alert">Couldn’t save your change. Try again or reopen Privacy.</p>}
          <output className="settings-save-feedback">
            {status === "saving" && "Saving…"}
            {status === "saved" && (choice?.interested ? "Preference saved" : "Preference removed")}
          </output>
        </>
      )}
    </div>
  );
}
