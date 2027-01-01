import type { JSX } from "nsh";
import { RevisionField } from "../revision/RevisionField";
import { ReviewField } from "./ReviewField";

export const slots: Record<string, () => JSX.Element> = {
  review: () => <ReviewField />,
  revision: () => <RevisionField />,
};
