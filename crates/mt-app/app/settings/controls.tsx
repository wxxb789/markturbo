import { Text, View, type JSX, type ViewRef } from "nsh";
import { Input } from "nsh/base";
import { Settings, type SettingsCommand, type SettingsField } from "app/native";
import { colorTiming, Pressable } from "../ui/Pressable";
import { Line } from "../ui/Line";
import { ui, uiText } from "../ui/tokens";
import { metrics } from "./bridge";

const textBox = ui.typeUiLine - 2 * ui.hairline;

const hover = "group-hover:underline group-focus-visible:underline";

function Rest(props: { children: string }) {
  return (
    <Text class="text-ink-rest" style={{ ...uiText, height: textBox }}>
      {props.children}
    </Text>
  );
}

export function Section(props: { label: string; children: JSX.Element }) {
  return (
    <View style={{ gap: ui.space3 }}>
      <Rest>{props.label}</Rest>
      {props.children}
    </View>
  );
}

export function Action(props: {
  testID: string;
  label: string;
  danger?: boolean;
  chosen?: boolean;
  disabled?: boolean;
  ref?: (node: ViewRef) => void;
  onPress: () => void;
}) {
  return (
    <Pressable
      ref={(node: ViewRef) => props.ref?.(node)}
      testID={props.testID}
      accessibilityLabel={props.label}
      accessibilityState={props.chosen === undefined ? undefined : { selected: props.chosen }}
      disabled={props.disabled}
      class="disabled:opacity-45"
      style={{ paddingHorizontal: ui.space1 / 2, paddingVertical: ui.space1 }}
      onPress={props.onPress}
    >
      <ActionText label={props.label} danger={props.danger} chosen={props.chosen} />
    </Pressable>
  );
}

function ActionText(props: { label: string; danger?: boolean; chosen?: boolean }) {
  const ink = () =>
    props.chosen
      ? "text-ink underline decoration-ink"
      : `text-ink-rest ${hover} ${
          props.danger
            ? "group-hover:text-danger group-focus-visible:text-danger"
            : "group-hover:text-ink group-focus-visible:text-ink"
        }`;
  return (
    <Text
      class={`transition-colors ${ink()}`}
      style={{
        ...uiText,
        ...colorTiming(),
        height: textBox,
        lineHeight: props.chosen === undefined ? ui.typeUiLine : textBox,
        textDecorationThickness: props.chosen ? metrics.selectionUnderline : "auto",
      }}
    >
      {props.label}
    </Text>
  );
}

export type Choice = { testID: string; label: string; chosen: boolean; command: SettingsCommand };

export function Choices(props: { testID: string; label: string; choices: Choice[] }) {
  return (
    <View
      testID={props.testID}
      role="radiogroup"
      accessibilityLabel={props.label}
      style={{ flexDirection: "row", flexWrap: "wrap", alignItems: "center", gap: ui.space3 }}
    >
      <If when={props.label}>
        <Line class="text-ink-rest">{props.label}</Line>
      </If>
      <Each of={props.choices} key={(choice: Choice) => choice.testID}>
        {(choice) => (
          <Action
            testID={choice().testID}
            label={choice().label}
            chosen={choice().chosen}
            onPress={() => Settings.run(choice().command)}
          />
        )}
      </Each>
    </View>
  );
}

export function Field(props: { label: string; field: JSX.Element; note: JSX.Element }) {
  return (
    <View style={{ gap: ui.space2 }}>
      <Rest>{props.label}</Rest>
      <View style={{ maxWidth: metrics.measureNarrow, height: metrics.fieldBoxH }}>{props.field}</View>
      <View style={{ maxWidth: metrics.measureNarrow, height: 2 * ui.typeUiLine }}>{props.note}</View>
    </View>
  );
}

export function TextField(props: {
  testID: string;
  label: string;
  value: string;
  placeholder: string;
  field: SettingsField;
}) {
  return (
    <View>
      <Input
        testID={props.testID}
        accessibilityLabel={props.label}
        defaultValue={props.value}
        autoCorrect={false}
        placeholder={props.placeholder}
        class="w-full"
        style={{
          fontFamily: ui.fontUi,
          fontSize: ui.typeUi,
          height: ui.typeUiLine - ui.hairline,
          backgroundColor: "transparent",
        }}
        onChange={({ value }) => Settings.edit(props.field, value)}
        onBlur={() => Settings.run("save")}
      />
      <Hairline />
    </View>
  );
}

export function Hairline() {
  return <View class="w-full bg-hairline" style={{ height: ui.hairline }} />;
}
