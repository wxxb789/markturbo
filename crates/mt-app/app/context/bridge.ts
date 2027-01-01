import { AgentContext } from "app/native";

export const model = await AgentContext.model();
export const strings = await AgentContext.strings();
export const light = AgentContext.light();
