import type { JSX } from "nsh";
import { GuardCard } from "../guard/Guard";
import { CompareHeader, CompareMore, Conflict } from "../notices/Conflict";
import { Recovery } from "../notices/Recovery";
import { StatusLine } from "../notices/StatusLine";
import { SettingsPage } from "./SettingsPage";

export const slots: Record<string, () => JSX.Element> = {
  settings: () => <SettingsPage />,
  "status-editor": () => <StatusLine surface="editor" />,
  "status-review": () => <StatusLine surface="review" />,
  recovery: () => <Recovery />,
  conflict: () => <Conflict />,
  "compare-header": () => <CompareHeader />,
  "compare-more": () => <CompareMore />,
  guard: () => <GuardCard />,
};
