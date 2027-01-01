import { View } from "nsh";
import { Revision } from "app/native";
import { Kbd } from "../ui/Kbd";
import { Line } from "../ui/Line";
import { QuietAction } from "../ui/Quiet";
import { ui } from "../ui/tokens";
import { Mono } from "../review/Mono";
import { Primary } from "../review/Primary";
import { model, strings } from "./bridge";

const wrapped = { flexDirection: "row", flexWrap: "wrap", alignItems: "center" } as const;

export function Decisions() {
  return (
    <View testID="revision-decisions" class="w-full" style={{ gap: ui.space2 }}>
      <View class="w-full" style={{ ...wrapped, gap: ui.space3 }}>
        <View testID="revision-pips" style={{ flexDirection: "row", alignItems: "center", gap: ui.space1 }}>
          <Each of={model().rows} key={(row) => row.ordinal}>
            {(row) => <View class={row().decision == null ? "bg-ink-faint" : "bg-ink"} style={{ width: 4, height: 4 }} />}
          </Each>
        </View>
        <Mono class="text-ink-rest">{model().decided}</Mono>
        <If when={model().hasDecisions}>
          <QuietAction testID="revision-undo" label={strings().undo} onPress={() => Revision.undo()} />
        </If>
        <If when={model().remaining != null}>
          <Line class="text-ink-caption">{model().remaining ?? ""}</Line>
        </If>
      </View>
      <View class="w-full" style={{ ...wrapped, justifyContent: "flex-start", gap: ui.space3 }}>
        <If when={!model().stale} else={<View style={{ height: 0 }} />}>
          <View style={{ flexDirection: "row", alignItems: "center", gap: ui.space2 }}>
            <If
              when={model().allDecided}
              else={<QuietAction testID="revision-done" label={strings().done} onPress={() => Revision.done()} />}
            >
              <Primary testID="revision-done" label={strings().done} onPress={() => Revision.done()} />
            </If>
            <Kbd>Ctrl+Enter</Kbd>
          </View>
        </If>
        <QuietAction testID="revision-copy" label={strings().copy} onPress={() => Revision.copyApproved()} />
        <QuietAction testID="revision-close" label={strings().close} onPress={() => Revision.close()} />
      </View>
    </View>
  );
}

export function KeyHints() {
  return (
    <View testID="revision-keys" style={{ ...wrapped, gap: ui.space3 }}>
      <Hint keys="A" label={strings().accept} />
      <Hint keys="R" label={strings().reject} />
      <Hint keys="J / K" label={strings().moveHint} />
      <Hint keys="Ctrl+Z" label={strings().undo} />
    </View>
  );
}

function Hint(props: { keys: string; label: string }) {
  return (
    <View style={{ flexDirection: "row", alignItems: "center", gap: ui.space1 }}>
      <Kbd>{props.keys}</Kbd>
      <Line class="text-ink-caption">{props.label}</Line>
    </View>
  );
}
