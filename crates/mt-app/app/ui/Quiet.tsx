import { Text, type ViewRef } from "nsh";
import { colorTiming, Pressable } from "./Pressable";
import { ui, uiText } from "./tokens";

type QuietProps = {
  testID: string;
  label: string;
  name?: string;
  disabled?: boolean;
  ref?: (node: ViewRef) => void;
  onPress: () => void;
};

export function QuietAction(props: QuietProps) {
  return (
    <Pressable
      ref={(node: ViewRef) => props.ref?.(node)}
      testID={props.testID}
      accessibilityLabel={props.name ?? props.label}
      disabled={props.disabled}
      class="disabled:opacity-45"
      style={{ paddingHorizontal: ui.space1 / 2, paddingVertical: ui.space1 }}
      onPress={props.onPress}
    >
      <ActionLabel
        class="text-ink-rest group-hover:text-ink group-hover:underline group-focus-visible:text-ink group-focus-visible:underline"
        height={ui.typeUiLine - 2 * ui.hairline}
      >
        {props.label}
      </ActionLabel>
    </Pressable>
  );
}

export function PrimaryAction(props: { testID: string; label: string; disabled?: boolean; onPress: () => void }) {
  return (
    <Pressable
      testID={props.testID}
      accessibilityLabel={props.label}
      disabled={props.disabled}
      class="border-ink-caption hover:border-ink focus-visible:border-ink disabled:opacity-45"
      style={{ paddingHorizontal: ui.space3, paddingVertical: ui.space2, borderWidth: ui.hairline }}
      onPress={props.onPress}
    >
      <ActionLabel class="text-ink group-hover:text-ink group-hover:underline group-focus-visible:text-ink group-focus-visible:underline">
        {props.label}
      </ActionLabel>
    </Pressable>
  );
}

function ActionLabel(props: { class: string; height?: number; children: string }) {
  return (
    <Text
      class={`transition-colors ${props.class}`}
      style={{ ...uiText, ...colorTiming(), height: props.height ?? "auto" }}
    >
      {props.children}
    </Text>
  );
}
