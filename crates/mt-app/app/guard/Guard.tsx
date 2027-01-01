import { computed, effect, signal, Text, untracked, View, type ViewRef } from "nsh";
import { Guard, type GuardCommand } from "app/native";
import { colorTiming, Pressable } from "../ui/Pressable";
import { Line } from "../ui/Line";
import { ui, uiText } from "../ui/tokens";
import { metrics, model } from "./bridge";

export function GuardCard() {
  const cancel = signal<ViewRef>();
  const serial = computed(() => model().serial);
  effect(() => {
    serial();
    const node = cancel();
    if (untracked(() => model().open)) node?.focus();
  });
  const closes = () => model().kind === "close" || model().kind === "quit";
  return (
    <View class="w-full" style={{ gap: ui.space4 }}>
      <Line class="text-ink">{model().headline}</Line>
      <Line class="text-ink-rest">{model().detail}</Line>
      <If when={model().notice}>
        <Line class="text-danger">{model().notice ?? ""}</Line>
      </If>
      <View class="w-full" style={{ flexDirection: "row", flexWrap: "wrap", gap: ui.space2 }}>
        <If when={closes()}>
          <Control testID="guard-save" command="save" choice="save" label={model().confirm} />
          <Control testID="guard-dont-save" command="discard" choice="discard" label={model().discard} danger />
        </If>
        <If when={model().kind === "reload"}>
          <Control testID="guard-reload" command="reload" choice="confirm" label={model().confirm} />
        </If>
        <If when={model().kind === "overwrite"}>
          <Control testID="guard-overwrite" command="overwrite" choice="confirm" label={model().confirm} danger />
        </If>
        <Control
          testID="guard-cancel"
          command="cancel"
          choice="cancel"
          label={model().cancel}
          onNode={(node) => cancel.set(node)}
        />
      </View>
    </View>
  );
}

function Control(props: {
  testID: string;
  command: GuardCommand;
  choice: string;
  label: string;
  danger?: boolean;
  onNode?: (node: ViewRef) => void;
}) {
  return (
    <View
      class={model().choice === props.choice ? "border-ink" : "border-transparent"}
      style={{ padding: metrics.focusRingOffset, borderWidth: metrics.focusRing }}
    >
      <View
        class={props.danger ? "border-hairline" : "border-ink-caption"}
        style={{
          width: metrics.buttonW,
          height: metrics.buttonH,
          alignItems: "center",
          justifyContent: "center",
          borderWidth: ui.hairline,
        }}
      >
        <Pressable
          ref={(node: ViewRef) => props.onNode?.(node)}
          testID={props.testID}
          accessibilityLabel={props.label}
          disabled={!model().open}
          class="w-full h-full disabled:opacity-45"
          style={{
            alignItems: "center",
            justifyContent: "center",
            paddingHorizontal: ui.space1 / 2,
            paddingVertical: ui.space1,
          }}
          onPress={() => Guard.run(props.command)}
        >
          <ControlText label={props.label} danger={props.danger} />
        </Pressable>
      </View>
    </View>
  );
}

function ControlText(props: { label: string; danger?: boolean }) {
  return (
    <Text
      class={`transition-colors ${props.danger ? "text-danger" : "text-ink"}`}
      style={{ ...uiText, ...colorTiming(), height: ui.typeUiLine - 2 * ui.hairline }}
    >
      {props.label}
    </Text>
  );
}
