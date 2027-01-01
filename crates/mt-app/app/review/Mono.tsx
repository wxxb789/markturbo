import { Text } from "nsh";
import { ui, uiText } from "../ui/tokens";

export function Mono(props: { class: string; children: string }) {
  return (
    <Text class={props.class} style={{ ...uiText, fontFamily: ui.fontSource }}>
      {props.children}
    </Text>
  );
}
