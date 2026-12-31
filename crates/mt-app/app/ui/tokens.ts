import { Ui } from "app/native";

export const ui = Ui.tokens();

export const easeOut = `cubic-bezier(${ui.easeOut.join(", ")})` as `cubic-bezier(${string})`;

export const uiText = {
  fontFamily: ui.fontUi,
  fontWeight: ui.weightUi,
  fontSize: ui.typeUi,
  lineHeight: ui.typeUiLine,
};
