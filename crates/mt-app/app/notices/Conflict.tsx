import { Text, View } from "nsh";
import { Notices } from "app/native";
import { colorTiming, Pressable } from "../ui/Pressable";
import { Kbd } from "../ui/Kbd";
import { Line } from "../ui/Line";
import { QuietAction } from "../ui/Quiet";
import { ui, uiText } from "../ui/tokens";
import { conflict, metrics } from "./bridge";

export function Conflict() {
  return (
    <View
      class="w-full"
      style={{ flexDirection: "row", flexWrap: "wrap", alignItems: "center", gap: ui.space3 }}
    >
      <View testID="conflict-label" style={{ flexGrow: 1, flexBasis: 0, minWidth: metrics.conflictLabelMinW }}>
        <Line class="text-ink">{conflict().label}</Line>
      </View>
      <If when={!conflict().missing}>
        <Compare />
      </If>
      <QuietAction
        testID="conflict-keep-mine"
        label={conflict().keepMine}
        disabled={!conflict().enabled}
        onPress={() => Notices.keepMine()}
      />
      <If when={!conflict().missing}>
        <QuietAction
          testID="conflict-use-disk"
          label={conflict().useDisk}
          disabled={!conflict().enabled}
          onPress={() => Notices.useDisk()}
        />
      </If>
      <QuietAction
        testID="conflict-save-as"
        label={conflict().saveAs}
        disabled={!conflict().enabled}
        onPress={() => Notices.saveAs()}
      />
      <If when={conflict().missing}>
        <QuietAction testID="conflict-close" label={conflict().close} onPress={() => Notices.closeConflicted()} />
      </If>
    </View>
  );
}

function Compare() {
  return (
    <Pressable
      testID="conflict-compare"
      accessibilityLabel={conflict().compare}
      disabled={!conflict().enabled}
      class="border-ink-caption hover:border-ink focus-visible:border-ink"
      style={{ paddingHorizontal: ui.space3, paddingVertical: ui.space2, borderWidth: ui.hairline }}
      onPress={() => Notices.toggleCompare()}
    >
      <CompareText />
    </Pressable>
  );
}

function CompareText() {
  return (
    <Text
      class={`text-ink ${conflict().comparing ? "underline" : ""}`}
      style={{ ...uiText, ...colorTiming() }}
    >
      {conflict().compare}
    </Text>
  );
}

export function CompareHeader() {
  return (
    <View
      class="w-full"
      style={{ flexDirection: "row", flexWrap: "wrap", alignItems: "center", gap: ui.space2 }}
    >
      <Text class="text-ink-rest" style={{ ...uiText, fontFamily: ui.fontSource }}>
        {conflict().counter}
      </Text>
      <View class="flex-1" />
      <Kbd>J</Kbd>
      <Kbd>K</Kbd>
      <QuietAction
        testID="conflict-previous"
        label={conflict().previous}
        onPress={() => Notices.stepDifference(-1)}
      />
      <QuietAction testID="conflict-next" label={conflict().next} onPress={() => Notices.stepDifference(1)} />
    </View>
  );
}

export function CompareMore() {
  return (
    <View class="w-full">
      <If when={conflict().more}>
        <Line class="text-ink-caption">{conflict().more ?? ""}</Line>
      </If>
    </View>
  );
}
