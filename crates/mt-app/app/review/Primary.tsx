import { Text, type ViewRef } from "nsh";
import { colorTiming, Pressable } from "../ui/Pressable";
import { ui, uiText } from "../ui/tokens";

export function Primary(props: {
  testID: string;
  label: string;
  disabled?: boolean;
  dim?: "45" | "50";
  ref?: (node: ViewRef) => void;
  onPress: () => void;
}) {
  return (
    <Pressable
      ref={(node: ViewRef) => props.ref?.(node)}
      testID={props.testID}
      accessibilityLabel={props.label}
      disabled={props.disabled}
      class={`border-ink-caption hover:border-ink focus-visible:border-ink ${props.dim === "50" ? "disabled:opacity-50" : "disabled:opacity-45"}`}
      style={{ paddingHorizontal: ui.space3, paddingVertical: ui.space2, borderWidth: ui.hairline }}
      onPress={props.onPress}
    >
      <Caption label={props.label} />
    </Pressable>
  );
}

function Caption(props: { label: string }) {
  return (
    <Text
      class="transition-colors text-ink group-hover:underline group-focus-visible:underline"
      style={{ ...uiText, ...colorTiming() }}
    >
      {props.label}
    </Text>
  );
}
