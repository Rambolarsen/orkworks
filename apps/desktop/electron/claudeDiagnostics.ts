// ADR 0165. A decoder belongs to one sidecar generation. Never pass through
// stdout, even when a line has a recognized prefix.
const labels = new Map([
  ["ORKWORKSD_CLAUDE_V1=working", "Working"],
  ["ORKWORKSD_CLAUDE_V1=idle", "Idle"],
  ["ORKWORKSD_CLAUDE_V1=needs_you", "Needs You"],
  ["ORKWORKSD_CLAUDE_V1=unknown", "Unknown"],
  ["ORKWORKSD_CLAUDE_V1=jobs_active", "Jobs active"],
  ["ORKWORKSD_CLAUDE_V1=jobs_active_idle_conflict", "Jobs active (Idle conflict)"],
  ["ORKWORKSD_CLAUDE_V1=jobs_inactive", "Jobs inactive"],
]);

export function claudeDiagnosticsEnabled(packaged: boolean, devServer: string | undefined,
  platform: NodeJS.Platform, arch: string): boolean {
  return !packaged && !!devServer?.trim() && platform === "darwin" && arch === "arm64";
}

export function createClaudeDecoder(emit: (label: string) => void) {
  const limit = Math.max(...Array.from(labels.keys(), key => key.length));
  let line: string | null = "";
  return (chunk: string) => {
    for (const char of chunk) {
      if (char === "\n") {
        const label = line === null ? undefined : labels.get(line);
        line = "";
        if (label) emit(label);
      } else if (line !== null) {
        line = line.length < limit ? line + char : null;
      }
    }
  };
}
