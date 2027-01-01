import type { JSX } from "nsh";
import { ContextField } from "./Field";

export const slots: Record<string, () => JSX.Element> = { context: () => <ContextField /> };
