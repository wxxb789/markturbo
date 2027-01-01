import { AgentEdit } from "app/native";

export const metrics = AgentEdit.metrics();
export const model = await AgentEdit.model();
export const strings = await AgentEdit.strings();
export const instruction = await AgentEdit.instruction();
