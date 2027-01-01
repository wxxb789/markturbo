import { View } from "nsh";
import { Review } from "app/native";
import { Line } from "../ui/Line";
import { QuietAction } from "../ui/Quiet";
import { ui } from "../ui/tokens";
import { model, strings } from "./bridge";
import { Footer } from "./Footer";
import { Primary } from "./Primary";
import { Result } from "./Result";

export function ReviewField() {
  return (
    <View class="w-full" style={{ flex: 1, minHeight: 0 }}>
      <View testID="review-lens" style={{ flexShrink: 0 }}>
        <View style={{ flexDirection: "row", alignItems: "center", gap: ui.space1 }}>
          <Line class="text-ink-rest">{strings().lens}</Line>
          <Line class="text-ink">{model().lens}</Line>
        </View>
      </View>
      <View class="w-full" style={{ flex: 1, minHeight: 0 }}>
        <If when={model().phase === "result"}>
          <Result>
            <Footer />
          </Result>
        </If>
        <If when={model().phase === "failure"}>
          <Failure />
        </If>
        <If when={model().phase === "loading"}>
          <Loading />
        </If>
        <If when={model().phase === "waiting"}>
          <View style={{ paddingTop: ui.space4 }}>
            <Line class="text-ink-rest">{strings().waiting}</Line>
          </View>
        </If>
        <If when={model().phase === "unavailable"}>
          <Unavailable />
        </If>
        <If when={model().phase === "cancelled"}>
          <View testID="review-cancelled" class="w-full" style={{ paddingTop: ui.space4, gap: ui.space3 }}>
            <Line class="text-ink-rest">{strings().cancelled}</Line>
            <QuietAction testID="review-again" label={strings().reviewAgain} onPress={() => Review.reviewAgain()} />
          </View>
        </If>
        <If when={model().phase === "empty"}>
          <View testID="review-empty" class="w-full" style={{ paddingTop: ui.space4 }}>
            <View testID="review-empty-copy">
              <Line class="text-ink-rest">{strings().empty}</Line>
            </View>
          </View>
        </If>
      </View>
    </View>
  );
}

function Failure() {
  return (
    <View testID="review-failure" class="w-full" style={{ paddingTop: ui.space4, gap: ui.space3 }}>
      <Line class={model().headlineDanger ? "text-danger" : "text-ink"}>{model().headline}</Line>
      <If when={model().detail != null}>
        <Line class="text-ink-caption">{model().detail ?? ""}</Line>
      </If>
      <Primary testID="review-again" label={model().action} onPress={() => Review.reviewAgain()} />
    </View>
  );
}

function Loading() {
  return (
    <View class="w-full" style={{ paddingTop: ui.space4, gap: ui.space3 }}>
      <View style={{ flexDirection: "row", flexWrap: "wrap", alignItems: "center", justifyContent: "space-between" }}>
        <Line class="text-ink-rest">{model().reviewingWith}</Line>
        <QuietAction testID="review-cancel" label={strings().cancel} onPress={() => Review.cancelWait()} />
      </View>
      <If when={model().slow}>
        <Line class="text-ink-caption">{strings().usuallySeconds}</Line>
      </If>
    </View>
  );
}

function Unavailable() {
  return (
    <View testID="review-unavailable" class="w-full" style={{ paddingTop: ui.space4, gap: ui.space3 }}>
      <Line class="text-ink">{model().headline}</Line>
      <Line class="text-ink-rest">{model().detail ?? ""}</Line>
      <View style={{ flexDirection: "row", flexWrap: "wrap", alignItems: "center", gap: ui.space4 }}>
        <Primary
          testID="review-open-settings"
          label={model().action}
          onPress={() => (model().notSetUp ? Review.openSettings() : Review.reviewAgain())}
        />
        <If when={model().notSetUp}>
          <QuietAction testID="review-again" label={strings().tryAgain} onPress={() => Review.reviewAgain()} />
        </If>
        <QuietAction testID="review-close" label={strings().close} onPress={() => Review.close()} />
      </View>
    </View>
  );
}
