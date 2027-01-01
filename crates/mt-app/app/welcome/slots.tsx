import type { JSX } from "nsh";
import { AgentEditField } from "../agent_edit/AgentEditField";
import { DropScreenPanel } from "../drop_screen/DropScreenPanel";
import { ReadingControls } from "../reading/ReadingControls";
import { WelcomeColumn } from "./WelcomeColumn";

export const slots: Record<string, () => JSX.Element> = {
  welcome: () => <WelcomeColumn />,
  reading: () => <ReadingControls />,
  "drop-screen": () => <DropScreenPanel />,
  "agent-edit": () => <AgentEditField />,
};
