import { Text } from "nsh";
import { uiText } from "./tokens";

export function Line(props: { class: string; testID?: string; children: string }) {
  return (
    <Text testID={props.testID} class={props.class} style={uiText}>
      {props.children}
    </Text>
  );
}
