import { Notices } from "app/native";

export const metrics = Notices.metrics();
export const status = await Notices.status();
export const statusOpacity = await Notices.statusOpacity();
export const statusRise = await Notices.statusRise();
export const recovery = await Notices.recovery();
export const conflict = await Notices.conflict();
