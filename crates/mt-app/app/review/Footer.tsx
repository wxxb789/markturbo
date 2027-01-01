import { Text, View, type ViewRef } from "nsh";
import { Review } from "app/native";
import { Kbd } from "../ui/Kbd";
import { Line } from "../ui/Line";
import { Pressable } from "../ui/Pressable";
import { QuietAction } from "../ui/Quiet";
import { ui } from "../ui/tokens";
import { model, strings } from "./bridge";
import { claimFocus } from "./claimFocus";
import { Mono } from "./Mono";
import { Primary } from "./Primary";

export function Footer() {
  return (
    <View testID="review-footer" class="w-full" style={{ gap: ui.space3, paddingBottom: ui.space2 }}>
      <View testID="review-legend" class="w-full" style={{ gap: ui.space2 }}>
        <View style={{ flexDirection: "row", alignItems: "center", flexWrap: "wrap", gap: ui.space4 }}>
          <View testID="review-legend-stated" style={{ flexDirection: "row", alignItems: "center", gap: ui.space2 }}>
            <View class="bg-emitter-plate dark:bg-transparent">
              <Text
                class="text-ember bg-linear-to-b from-transparent via-ember-bloom to-transparent"
                style={{ fontFamily: ui.fontSource, fontSize: 12.5, lineHeight: 16 }}
              >
                {strings().words}
              </Text>
            </View>
            <Line class="text-ink-rest">{strings().statedInTheText}</Line>
          </View>
          <View testID="review-legend-inferred" style={{ flexDirection: "row", alignItems: "center", gap: ui.space2 }}>
            <View
              testID="review-legend-inferred-swatch"
              class="border-l-haze-edge bg-linear-to-r from-haze to-transparent"
              style={{ width: 26, height: 16, borderLeftWidth: 2 }}
            />
            <Line class="text-ink-rest">{strings().inferred}</Line>
          </View>
        </View>
        <Stepper />
      </View>
      <Actions />
    </View>
  );
}

function Stepper() {
  return (
    <View
      testID="review-findings-stepper"
      style={{ flexDirection: "row", flexWrap: "wrap", alignItems: "center", gap: ui.space2 }}
    >
      <View testID="review-findings-count">
        <Mono class="text-ink-rest">{model().findingsCount}</Mono>
      </View>
      <If when={model().findings > 0}>
        <Pressable
          testID="review-findings-step"
          accessibilityLabel={strings().nextFinding}
          onPress={() => Review.step(1)}
        >
          <Kbd>J</Kbd>
        </Pressable>
        <Line class="text-ink-rest">/</Line>
        <Pressable
          testID="review-findings-back"
          accessibilityLabel={strings().previousFinding}
          onPress={() => Review.step(-1)}
        >
          <Kbd>K</Kbd>
        </Pressable>
        <Line class="text-ink-rest">{strings().stepThrough}</Line>
      </If>
    </View>
  );
}

function Actions() {
  return (
    <View
      testID="review-actions"
      class="w-full"
      style={{ flexDirection: "row", flexWrap: "wrap", alignItems: "center", gap: ui.space2 }}
    >
      <If when={!model().stale} else={<View />}>
        <If
          when={model().done}
          else={
            <QuietAction
              testID="review-prepare"
              label={strings().prepareRevision}
              disabled={model().revisionWaiting}
              onPress={() => Review.prepare()}
            />
          }
        >
          <PrepareNext />
        </If>
      </If>
      <If when={model().revisionWaiting && !model().stale}>
        <Line class="text-ink-caption">{strings().revisionWaiting}</Line>
      </If>
      <QuietAction testID="review-close" label={strings().close} onPress={() => Review.close()} />
    </View>
  );
}

function PrepareNext() {
  const claim = claimFocus(() => "prepare");
  return (
    <Primary
      testID="review-prepare"
      label={strings().prepareRevision}
      disabled={model().revisionWaiting}
      ref={(node: ViewRef) => claim(node)}
      onPress={() => Review.prepare()}
    />
  );
}
