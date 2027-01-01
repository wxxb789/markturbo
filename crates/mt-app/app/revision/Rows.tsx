import { computed, effect, Scroll, signal, Text, View, type ViewRef } from "nsh";
import { Revision, RevisionAddedLine, RevisionBloom, RevisionHalo } from "app/native";
import { Line } from "../ui/Line";
import { Pressable } from "../ui/Pressable";
import { QuietAction } from "../ui/Quiet";
import { ui, uiText } from "../ui/tokens";
import { Primary } from "../review/Primary";
import { metrics, model, strings } from "./bridge";

type Row = ReturnType<typeof model>["rows"][number];

export function Rows() {
  return (
    <Scroll
      testID="revision-rows"
      class="w-full"
      style={{ flex: 1, minHeight: 0 }}
      contentStyle={{ flexGrow: 1, justifyContent: "center" }}
    >
      <View class="w-full" style={{ gap: ui.space2 }}>
        <Each of={model().rows} key={(row) => row.ordinal}>
          {(row) => <HunkRow row={row()} />}
        </Each>
      </View>
    </Scroll>
  );
}

function HunkRow(props: { row: Row }) {
  const node = signal<ViewRef>();
  const docked = computed(() => model().docked === props.row.ordinal);
  effect(() => {
    // `J`/`K` stepping stays instant: the reveal is unanimated, in the press frame.
    if (docked()) node()?.reveal({ vertical: "center", animated: false });
  });
  return (
    <View ref={(next: ViewRef) => node.set(next)} class="w-full">
      <If when={docked()} else={<OneLine row={props.row} />}>
        <Proposal />
      </If>
    </View>
  );
}

function OneLine(props: { row: Row }) {
  return (
    <Pressable
      role={undefined}
      focusable
      accessibilityLabel={props.row.label}
      class="w-full"
      style={{ flexDirection: "row", alignItems: "center", gap: ui.space3 }}
      onPress={() => Revision.moveTo(props.row.ordinal)}
    >
      <View style={{ width: 24 }}>
        <Text class="text-ink-caption" style={uiText}>
          {props.row.number}
        </Text>
      </View>
      <Text
        class={props.row.decision == null ? "text-ember" : props.row.decision ? "text-ink-rest" : "text-ink-caption"}
        style={uiText}
      >
        {props.row.digest}
      </Text>
    </Pressable>
  );
}

function Proposal() {
  const proposal = () => model().proposal;
  const source = { fontFamily: ui.fontSource, fontSize: metrics.typeSource, lineHeight: metrics.typeSourceLine };
  const before = () => proposal()?.before ?? [];
  const after = () => proposal()?.after ?? [];
  return (
    <View testID="revision-proposal" class="relative w-full" style={{ gap: ui.space3 }}>
      <RevisionHalo />
      <Scroll testID="revision-proposal-text" class="w-full" style={{ maxHeight: metrics.hunkViewMaxH }}>
        <View class="w-full" style={{ gap: ui.space3 }}>
          <If when={proposal()?.decision != null}>
            <View testID="revision-proposal-decision">
              <Line class="text-ink-rest">{proposal()?.decision ?? ""}</Line>
            </View>
          </If>
          <Line class="text-ink-rest">{proposal()?.rationale ?? ""}</Line>
          <If when={before().length > 0}>
            <View testID="revision-proposal-before" class="w-full">
              <Each of={before().map((_, index) => index)}>
                {(index) => (
                  <Text
                    class="text-removed decoration-removed"
                    style={{
                      ...source,
                      textDecorationLine: "underline line-through",
                      textDecorationThickness: ui.hairline,
                    }}
                  >
                    {before()[index()] ?? ""}
                  </Text>
                )}
              </Each>
            </View>
          </If>
          <If when={after().length > 0}>
            <View testID="revision-proposal-after" accessibilityLabel={strings().proposed} class="w-full">
              <View class="w-full bg-added-plate">
                <Each of={after().map((_, index) => index)}>
                  {(index) => <RevisionAddedLine content={after()[index()] ?? ""} />}
                </Each>
              </View>
              <RevisionBloom />
            </View>
          </If>
        </View>
      </Scroll>
      <If when={proposal()?.blocked}>
        <View testID="revision-proposal-blocked">
          <Line class="text-ink">{strings().cannotApply}</Line>
        </View>
      </If>
      <View style={{ flexDirection: "row", flexWrap: "wrap", alignItems: "center", gap: ui.space3 }}>
        <Primary
          testID="revision-accept"
          label={strings().accept}
          disabled={proposal()?.acceptDisabled}
          dim="50"
          onPress={() => Revision.decide(true)}
        />
        <QuietAction testID="revision-reject" label={strings().reject} onPress={() => Revision.decide(false)} />
      </View>
    </View>
  );
}
