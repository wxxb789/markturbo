import { reduceMotion, Text, View } from "nsh";
import { Notices } from "app/native";
import { colorTiming, Pressable } from "../ui/Pressable";
import { Line } from "../ui/Line";
import { ui, uiText } from "../ui/tokens";
import { status, statusOpacity, statusRise } from "./bridge";

export function StatusLine(props: { surface: "editor" | "review" | "settings" }) {
  const mine = () => status().surface === props.surface;
  const motion = reduceMotion() ? {} : { translateY: statusRise };
  return (
    <View testID="status" class="w-full" style={{ paddingTop: ui.space3 }}>
      <View
        class="w-full"
        style={{
          flexDirection: "row",
          justifyContent: "flex-end",
          alignItems: "center",
          gap: ui.space2,
          height: ui.typeUiLine,
          opacity: statusOpacity,
          ...motion,
        }}
      >
        <Text
          class={status().error ? "text-danger" : "text-ink-rest"}
          style={{ ...uiText, flexGrow: 1, flexBasis: 0, flexShrink: 1, minWidth: 0, numberOfLines: 1 }}
        >
          {mine() ? status().text : ""}
          <Text style={{ fontFamily: ui.fontSource }}>{mine() ? status().count : ""}</Text>
        </Text>
        <If when={mine() && status().action !== undefined && status().action !== null}>
          <Undo surface={props.surface} />
        </If>
      </View>
    </View>
  );
}

function Undo(props: { surface: string }) {
  const label = () => status().action ?? "";
  return (
    <View
      style={{
        flexDirection: "row",
        alignItems: "center",
        gap: ui.space2,
        maxWidth: props.surface === "editor" ? status().undoMaxEditor : status().undoMaxFull,
      }}
    >
      <Line class="text-ink-caption">{"\u00b7"}</Line>
      <Pressable
        testID="status-undo"
        accessibilityLabel={label()}
        style={{ flexShrink: 1 }}
        onPress={() => Notices.undo()}
      >
        <UndoLabel label={label()} />
      </Pressable>
    </View>
  );
}

function UndoLabel(props: { label: string }) {
  return (
    <Text
      testID="status-action"
      class="transition-colors text-ink-rest group-hover:text-ink group-hover:underline group-focus-visible:text-ink group-focus-visible:underline"
      style={{ ...uiText, ...colorTiming(), numberOfLines: 1 }}
    >
      {props.label}
    </Text>
  );
}
