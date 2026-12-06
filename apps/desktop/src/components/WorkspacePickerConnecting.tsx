import { getWorkspacePickerConnectingCopy } from "../workspacePickerState";

export interface WorkspacePickerConnectingProps {
  pendingWorkspacePath: string | null;
}

export function WorkspacePickerConnecting({ pendingWorkspacePath }: WorkspacePickerConnectingProps) {
  const { headline, subtitle } = getWorkspacePickerConnectingCopy(pendingWorkspacePath);
  return (
    <div className="workspace-picker-connecting" role="status" aria-live="polite">
      <div className="workspace-picker-connecting-bar" aria-hidden="true" />
      <div className="workspace-picker-connecting-body">
        <span className="workspace-picker-connecting-spinner" aria-hidden="true" />
        <strong className="workspace-picker-connecting-headline">{headline}</strong>
        <p className="workspace-picker-connecting-subtitle">{subtitle}</p>
      </div>
    </div>
  );
}
