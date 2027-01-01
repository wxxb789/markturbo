import {
  colorScheme,
  computed,
  createAnimatedValue,
  Easing,
  effect,
  reduceMotion,
  Text,
  untracked,
  View,
  type Accessor,
} from "nsh";
import { Button, Checkbox } from "nsh/base";
import { AgentContext, type ContextSource } from "app/native";
import { feedback, plate } from "../rail/feedback";
import { QuietAction } from "../ui/Quiet";
import { ui, uiText } from "../ui/tokens";
import { light, strings } from "./bridge";
import { linked } from "./Inventory";

const ORDINAL_W = 20;
const easeOut = Easing.bezier(ui.easeOut[0]!, ui.easeOut[1]!, ui.easeOut[2]!, ui.easeOut[3]!);
const mono = { fontFamily: ui.fontSource, fontSize: light.typeSource, lineHeight: light.typeSourceLine };

export function Source(props: { row: Accessor<ContextSource>; expanded: boolean; toggle: () => void }) {
  const included = computed(() => props.row().included);
  // Outbound-data light: white-hot while included, ambient ink when not.
  const level = createAnimatedValue(untracked(included) ? 1 : 0);
  let lit = untracked(included);
  effect(() => {
    const next = included();
    if (next === lit) return;
    lit = next;
    level.stop();
    const reduced = untracked(reduceMotion);
    void level.timing(
      next ? 1 : 0,
      reduced
        ? { duration: ui.reducedCrossfadeMs, easing: "easeInOut" }
        : next
          ? { duration: light.igniteMs, easing: "linear" }
          : { duration: light.decayMs, easing: easeOut },
    );
  });
  const dark = () => colorScheme() === "dark";
  const leaving = () => (dark() ? light.darkLeaving : light.lightLeaving);
  const glyph = (cold: string) => level.interpolate({ inputRange: [0, 1], outputRange: [cold, leaving()] });
  const press = feedback();
  return (
    <View style={{ flexDirection: "column", gap: ui.space1 }}>
      <View style={{ flexDirection: "row", alignItems: "center", gap: ui.space2 }}>
        <View style={{ flex: 1, minWidth: 0, flexDirection: "column" }}>
          <View style={{ flexDirection: "row", alignItems: "center", gap: ui.space2 }}>
            <View style={{ width: ORDINAL_W, flexShrink: 0 }}>
              <Text style={{ ...mono, color: glyph(dark() ? light.darkInk : light.lightInk) }}>{props.row().number}</Text>
            </View>
            <View
              testID={`context-source-${props.row().index}`}
              class="bg-transparent"
              style={{ flex: 1, minWidth: 0 }}
            >
              <Button
                accessibilityLabel={props.expanded ? props.row().hideLabel : props.row().showLabel}
                class={`bg-transparent rounded-none ${linked} ${plate}`}
                style={{ ...press.timing(), width: "100%", paddingHorizontal: 0, paddingVertical: 0 }}
                {...press.events}
                onPress={props.toggle}
              >
                <Text
                  class="truncate"
                  style={{ ...mono, width: "100%", color: glyph(dark() ? light.darkInkRest : light.lightInkRest) }}
                >
                  {props.row().pathLabel}
                </Text>
              </Button>
            </View>
          </View>
          <View
            style={{
              width: "100%",
              height: ui.hairline,
              backgroundColor: level.interpolate({ inputRange: [0, 1], outputRange: ["transparent", leaving()] }),
            }}
          />
        </View>
        <If when={props.row().includable}>
          <Include row={props.row} />
        </If>
      </View>
      <View style={{ paddingLeft: ORDINAL_W + ui.space2 }}>
        <Text class="text-ink-caption" style={uiText}>
          {props.row().detail}
          <Text style={{ fontFamily: ui.fontSource }}>{props.row().count}</Text>
        </Text>
      </View>
      <If when={props.expanded}>
        <View style={{ flexDirection: "column", gap: ui.space2, paddingLeft: ORDINAL_W + ui.space2 }}>
          <If when={props.row().preview != null}>
            <Text class="text-ink-rest" style={mono}>
              {props.row().preview ?? ""}
            </Text>
          </If>
          <QuietAction
            testID={`context-open-${props.row().index}`}
            label={strings().open}
            name={props.row().openLabel}
            onPress={() => AgentContext.openSource(props.row().index)}
          />
        </View>
      </If>
    </View>
  );
}

function Include(props: { row: Accessor<ContextSource> }) {
  const press = feedback();
  const included = () => props.row().included;
  return (
    <View testID={`context-include-${props.row().index}`} class="bg-transparent" style={{ flexShrink: 0 }}>
      <Checkbox
        checked={included()}
        onChange={({ checked }) => AgentContext.include(props.row().index, checked)}
        accessibilityLabel={props.row().includeLabel}
        class={`bg-transparent cursor-pointer hover:underline focus-visible:underline ${plate}`}
        style={{
          ...press.timing(),
          flexDirection: "row",
          alignItems: "center",
          gap: ui.space2,
          paddingHorizontal: ui.space1,
          paddingVertical: ui.space1,
        }}
        onMouseEnter={press.events.onMouseEnter}
        onMouseLeave={press.events.onMouseLeave}
        indicator={
          <View
            class={included() ? "bg-ink border-ink" : "bg-transparent border-ink-caption"}
            style={{ width: 11, height: 11, borderWidth: ui.hairline }}
          />
        }
      >
        <Text class={included() ? "text-ink" : "text-ink-rest"} style={uiText}>
          {strings().include}
        </Text>
      </Checkbox>
    </View>
  );
}
