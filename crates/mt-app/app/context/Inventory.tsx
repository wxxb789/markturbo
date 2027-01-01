import { signal, Text, View } from "nsh";
import { Button } from "nsh/base";
import type { ContextItem } from "app/native";
import { feedback, plate } from "../rail/feedback";
import { Line } from "../ui/Line";
import { QuietAction } from "../ui/Quiet";
import { ui, uiText } from "../ui/tokens";
import { model, strings } from "./bridge";

export const linked = "cursor-pointer hover:text-ink hover:underline focus-visible:text-ink focus-visible:underline";

type InventoryProps = {
  label: string;
  items: ContextItem[];
  ink: string;
  prefix: "context-instruction-" | "context-skill-";
  open: (index: number) => void;
};

export function Inventory(props: InventoryProps) {
  return (
    <If when={props.items.length > 0}>
      <View style={{ flexDirection: "column", gap: ui.space2 }}>
        <View style={{ flexDirection: "row", alignItems: "center", gap: ui.space2 }}>
          <Line class="text-ink-rest">{props.label}</Line>
          <Line class="text-ink-caption">{`(${props.items.length})`}</Line>
        </View>
        <Each of={props.items} key={(item) => item.key}>
          {(item) => {
            const press = feedback();
            return (
              <View
                testID={`${props.prefix}${item().index}`}
                style={{ flexDirection: "row", alignItems: "center", gap: ui.space2 }}
              >
                <Button
                  accessibilityLabel={`${item().label} \u00b7 ${item().origin}`}
                  class={`bg-transparent rounded-none ${linked} ${plate}`}
                  style={{ ...press.timing(), paddingHorizontal: 0, paddingVertical: ui.space1 }}
                  {...press.events}
                  onPress={() => props.open(item().index)}
                >
                  <View style={{ flexDirection: "row", alignItems: "center", gap: ui.space2 }}>
                    <Text class={props.ink} style={uiText}>
                      {item().label}
                    </Text>
                    <Text class="text-ink-caption" style={uiText}>
                      {item().origin}
                    </Text>
                  </View>
                </Button>
              </View>
            );
          }}
        </Each>
      </View>
    </If>
  );
}

export function Assumptions() {
  const open = signal(false);
  return (
    <If when={model().assumptions.length > 0}>
      <View style={{ flexDirection: "column", gap: ui.space2 }}>
        <QuietAction
          testID="context-profile-details"
          label={strings().profileRules}
          onPress={() => open.update((before) => !before)}
        />
        <If when={open()}>
          <View style={{ flexDirection: "column", gap: ui.space2 }}>
            <Each of={model().assumptions}>{(text) => <Line class="text-ink-caption">{text()}</Line>}</Each>
          </View>
        </If>
      </View>
    </If>
  );
}
