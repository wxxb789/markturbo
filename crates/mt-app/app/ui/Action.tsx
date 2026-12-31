import { Text, type AccessibilityState } from "nsh";
import { colorTiming, Pressable } from "./Pressable";
import { ui, uiText } from "./tokens";

type ActionProps = {
  testID: string;
  label: string;
  strong?: boolean;
  disabled?: boolean;
  description?: string;
  accessibilityState?: AccessibilityState;
  onPress: () => void;
};

const hover =
  "group-hover:text-ink group-hover:underline group-hover:decoration-ink group-focus-visible:text-ink group-focus-visible:underline group-focus-visible:decoration-ink";

export function Action(props: ActionProps) {
  return (
    <Pressable
      testID={props.testID}
      accessibilityLabel={props.label}
      accessibilityDescription={props.description}
      accessibilityState={props.accessibilityState}
      disabled={props.disabled}
      class="disabled:opacity-45"
      style={{ paddingHorizontal: ui.space1, paddingVertical: ui.space1 }}
      onPress={props.onPress}
    >
      <ActionText label={props.label} strong={props.strong} />
    </Pressable>
  );
}

function ActionText(props: { label: string; strong?: boolean }) {
  return (
    <Text
      class={`transition-colors underline-offset-4 ${props.strong ? "text-ink underline decoration-ink-34" : "text-ink-rest"} ${hover}`}
      style={{
        ...uiText,
        ...colorTiming(),
        fontFamily: props.strong ? ui.fontMedium : ui.fontUi,
        fontWeight: props.strong ? ui.weightMedium : ui.weightUi,
      }}
    >
      {props.label}
    </Text>
  );
}
