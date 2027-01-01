import type { JSX } from "nsh";
import { slots as context } from "./context/slots";
import { slots as review } from "./review/slots";
import { slots as settings } from "./settings/slots";
import { slots as welcome } from "./welcome/slots";

const slots: Record<string, () => JSX.Element> = { ...context, ...review, ...settings, ...welcome };

export function renderSlot(name: string): JSX.Element {
  return slots[name]?.();
}
