import { Text, type JSX } from "nsh";
import { colorTiming } from "./Pressable";
import { uiText } from "./tokens";

type LabelProps = {
  class: string;
  testID?: string;
  truncate?: boolean;
  grow?: boolean;
  children?: JSX.Element;
};

export function Label(props: LabelProps) {
  return (
    <Text
      testID={props.testID}
      class={`transition-colors ${props.class}`}
      style={{
        ...uiText,
        ...colorTiming(),
        flexGrow: props.grow ? 1 : 0,
        flexBasis: props.grow ? 0 : "auto",
        flexShrink: props.truncate ? 1 : 0,
        minWidth: 0,
        numberOfLines: props.truncate ? 1 : 0,
      }}
    >
      {props.children}
    </Text>
  );
}
