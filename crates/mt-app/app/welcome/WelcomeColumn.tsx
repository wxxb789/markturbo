import { model } from "./bridge";
import { Start } from "./Start";
import { WorkspaceHome } from "./WorkspaceHome";

export function WelcomeColumn() {
  return (
    <If when={model().hasWorkspace} else={<Start />}>
      <WorkspaceHome />
    </If>
  );
}
