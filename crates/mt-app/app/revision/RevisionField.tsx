import { View } from "nsh";
import { Revision } from "app/native";
import { Kbd } from "../ui/Kbd";
import { Line } from "../ui/Line";
import { QuietAction } from "../ui/Quiet";
import { ui } from "../ui/tokens";
import { Mono } from "../review/Mono";
import { Primary } from "../review/Primary";
import { model, strings } from "./bridge";
import { Decisions, KeyHints } from "./Decisions";
import { Rows } from "./Rows";

export function RevisionField() {
  return (
    <View class="w-full" style={{ flex: 1, minHeight: 0, gap: ui.space3 }}>
      <If when={model().foreign}>
        <View
          testID="revision-stale"
          style={{ flexDirection: "row", flexWrap: "wrap", alignItems: "center", gap: ui.space3 }}
        >
          <Line class="text-ink">{strings().otherDocument}</Line>
          <Primary testID="revision-review-again" label={strings().reviewAgain} onPress={() => Revision.reviewAgain()} />
        </View>
      </If>
      <If when={model().status != null}>
        <Outcome />
      </If>
      <If when={model().busy}>
        <View
          testID="revision-busy"
          style={{ flexDirection: "row", flexWrap: "wrap", alignItems: "center", gap: ui.space3 }}
        >
          <Line class="text-ink-rest">{strings().revising}</Line>
          <QuietAction testID="revision-cancel" label={strings().cancel} onPress={() => Revision.cancel()} />
          <Kbd>Esc</Kbd>
        </View>
      </If>
      <If when={model().rows.length > 0}>
        <Rows />
        <Decisions />
        <KeyHints />
      </If>
    </View>
  );
}

function Outcome() {
  return (
    <View style={{ flexDirection: "row", alignItems: "center", flexWrap: "wrap", gap: ui.space3 }}>
      <Line class={model().statusError ? "text-danger" : "text-ink-rest"}>{model().status ?? ""}</Line>
      <If when={model().discarded != null}>
        <Mono class="text-ink-caption">{model().discarded ?? ""}</Mono>
      </If>
      <If when={model().rows.length === 0}>
        <QuietAction testID="revision-dismiss" label={strings().dismiss} onPress={() => Revision.dismiss()} />
      </If>
    </View>
  );
}
