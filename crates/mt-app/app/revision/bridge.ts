import { Revision } from "app/native";

export const model = await Revision.model();
export const strings = await Revision.strings();
export const metrics = Revision.metrics();
