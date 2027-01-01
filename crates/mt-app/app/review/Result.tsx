import { computed, Scroll, View, windowSize, type JSX, type ViewRef } from "nsh";
import { currentWindow } from "nsh/desktop";
import { Review, ReviewBloom, ReviewVoice } from "app/native";
import { Line } from "../ui/Line";
import { QuietAction } from "../ui/Quiet";
import { ui } from "../ui/tokens";
import { model, strings } from "./bridge";
import { claimFocus } from "./claimFocus";
import { Primary } from "./Primary";
import { Questions } from "./Questions";

export function Result(props: { children: JSX.Element }) {
  return (
    <View class="w-full" style={{ flex: 1, minHeight: 0, gap: ui.space4 }}>
      <If when={model().stale}>
        <StaleBanner />
      </If>
      <If when={model().partial}>
        <View testID="review-partial" class="w-full" style={{ gap: ui.space1 }}>
          <Line class="text-ink">{strings().partial}</Line>
          <Line class="text-ink-caption">{strings().partialHint}</Line>
        </View>
      </If>
      <Intent />
      <If when={model().docked}>
        <Docked />
      </If>
      <If when={model().hasQuestions}>
        <Questions />
      </If>
      {props.children}
    </View>
  );
}

function StaleBanner() {
  const claim = claimFocus(() => "again");
  return (
    <View testID="review-stale" class="w-full" style={{ gap: ui.space2 }}>
      <View style={{ flexDirection: "row", flexWrap: "wrap", alignItems: "center", justifyContent: "space-between" }}>
        <Line class="text-ink">{strings().stale}</Line>
        <Primary testID="review-again" label={strings().reviewAgain} ref={(node: ViewRef) => claim(node)} onPress={() => Review.reviewAgain()} />
      </View>
    </View>
  );
}

function Intent() {
  const window = currentWindow();
  // A quarter of the window below the title row, so the question and footer stay visible.
  const maxHeight = computed(() => {
    const height = Math.max(windowSize().height - Math.max(ui.titleRowH, window.titleBar().height), 320);
    return Math.min(Math.max(height * 0.25, 120), 260);
  });
  return (
    <View
      testID="review-intent"
      class="w-full"
      style={{ gap: ui.space2, paddingTop: model().stale || model().partial ? 0 : ui.space4 }}
    >
      <Line class="text-ink-rest">{strings().understood}</Line>
      <ReviewVoice content={model().goal} emitter="goal" stale={model().stale} />
      <If when={model().sections.length > 0}>
        <View style={{ alignItems: "flex-start", gap: ui.space2 }}>
          <QuietAction testID="review-all-fields" label={strings().allFields} onPress={() => Review.toggleAllFields()} />
          <If when={model().allFields}>
            <Scroll testID="review-fields" class="w-full" style={{ maxHeight: maxHeight() }}>
              <View class="w-full" style={{ gap: ui.space3, paddingTop: ui.space2 }}>
                <Each of={model().sections} key={(section) => section.title}>
                  {(section) => (
                    <View testID="review-section" style={{ gap: ui.space1 }}>
                      <Line class="text-ink-rest">{section().title}</Line>
                      <Each of={section().items.map((_, index) => index)}>
                        {(index) => <Line class="text-ink">{section().items[index()] ?? ""}</Line>}
                      </Each>
                    </View>
                  )}
                </Each>
              </View>
            </Scroll>
          </If>
        </View>
      </If>
    </View>
  );
}

function Docked() {
  return (
    <View testID="review-docked" class="w-full">
      <View testID="review-finding" class="w-full" style={{ gap: ui.space2 }}>
        <View style={{ flexDirection: "row", alignItems: "center" }}>
          <View testID="review-finding-kind">
            <Line class="text-ink-rest">{model().docked?.kind ?? ""}</Line>
          </View>
          <View>
            <Line class="text-ink-caption">{model().docked?.lines ?? ""}</Line>
          </View>
        </View>
        <ReviewVoice
          content={model().docked?.text ?? ""}
          emitter={model().docked?.emitter ?? ""}
          stale={model().stale}
        />
      </View>
      <ReviewBloom emitter={model().docked?.emitter ?? ""} />
    </View>
  );
}
