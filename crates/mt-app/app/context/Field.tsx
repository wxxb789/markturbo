import { Scroll, signal, Text, View, windowSize } from "nsh";
import { currentWindow } from "nsh/desktop";
import { AgentContext } from "app/native";
import { Pressable } from "../ui/Pressable";
import { Line } from "../ui/Line";
import { QuietAction } from "../ui/Quiet";
import { Label } from "../ui/Text";
import { ui, uiText } from "../ui/tokens";
import { sizes } from "../rail/bridge";
import { model, strings } from "./bridge";
import { Inventory, Assumptions } from "./Inventory";
import { Source } from "./Source";

export function ContextField() {
  // By path, so a re-resolution never unfolds another file in the same slot.
  const unfolded = signal<string | null>(null);
  const window = currentWindow();
  // A slot's content sits in a view as tall as it is, so it cannot flex to
  // the field: the height is spelled out, as the field's own is in Rust.
  const height = () => windowSize().height - Math.max(ui.titleRowH, window.titleBar().height) - sizes.space5;
  return (
    <View style={{ width: "100%", height: Math.max(height(), 0), flexDirection: "column" }}>
      <View style={{ flexDirection: "column", flexShrink: 0, gap: ui.space1 }}>
        <Line class="text-ink">{strings().title}</Line>
        <If when={model().sourceCount > 0}>
          <Line class="text-ink-rest">{strings().orderCaption}</Line>
        </If>
        <If when={model().sourceCount > 1}>
          <Line class="text-ink-caption">{strings().laterOverrides}</Line>
        </If>
      </View>
      <Scroll
        style={{
          width: "100%",
          flex: 1,
          minHeight: 0,
          flexDirection: "column",
          gap: ui.space4,
          paddingTop: ui.space4,
        }}
      >
        <If when={model().busy}>
          <Line class="text-ink-rest">{strings().resolving}</Line>
        </If>
        <If when={model().error != null}>
          <Line class="text-danger">{model().error ?? ""}</Line>
        </If>
        <If when={model().status != null}>
          <Line class="text-ink-caption">{model().status ?? ""}</Line>
        </If>
        <If when={model().diagnostics.length > 0}>
          <View style={{ flexDirection: "column", gap: ui.space2 }}>
            <Each of={model().diagnostics} key={(row) => row.key}>
              {(row) => (
                <Text
                  class={
                    row().severity === "error"
                      ? "text-danger"
                      : row().severity === "warning"
                        ? "text-ink-rest"
                        : "text-ink-caption"
                  }
                  style={uiText}
                >
                  {row().message}
                </Text>
              )}
            </Each>
          </View>
        </If>
        <If when={model().noSources}>
          <Line class="text-ink-caption">{strings().noSources}</Line>
        </If>
        <Each of={model().sources} key={(row) => row.key}>
          {(row) => (
            <Source
              row={row}
              expanded={unfolded() === row().path}
              toggle={() => unfolded.update((open) => (open === row().path ? null : row().path))}
            />
          )}
        </Each>
        <Inventory
          label={strings().notApplied}
          items={model().instructions}
          ink="text-afterimage-ink"
          prefix="context-instruction-"
          open={(index) => AgentContext.openInstruction(index)}
        />
        <Inventory
          label={strings().skills}
          items={model().skills}
          ink="text-ink-rest"
          prefix="context-skill-"
          open={(index) => AgentContext.openSkill(index)}
        />
        <Assumptions />
        <If when={model().projectRoot != null}>
          <Line class="text-ink-caption">{model().projectRoot ?? ""}</Line>
        </If>
      </Scroll>
      <View
        style={{ flexDirection: "row", flexWrap: "wrap", alignItems: "center", gap: ui.space4, paddingTop: ui.space4 }}
      >
        <Review />
        <QuietAction testID="context-refresh" label={strings().refresh} onPress={() => AgentContext.refresh()} />
        <QuietAction testID="context-close" label={strings().close} onPress={() => AgentContext.close()} />
      </View>
    </View>
  );
}

function Review() {
  return (
    <View style={{ flexDirection: "row", alignItems: "center", gap: ui.space2, minWidth: 0, flexShrink: 1 }}>
      <Pressable
        testID="context-review"
        accessibilityLabel={model().reviewLabel}
        disabled={model().reviewDisabled}
        class="border-ink-caption hover:border-ink focus-visible:border-ink disabled:opacity-50"
        style={{ paddingHorizontal: ui.space3, paddingVertical: ui.space2, borderWidth: ui.hairline }}
        onPress={() => AgentContext.review()}
      >
        <Label class="text-ink group-hover:underline group-focus-visible:underline">{model().reviewLabel}</Label>
      </Pressable>
      <If when={model().reviewWaiting}>
        <View testID="context-review-wait" style={{ flexShrink: 1, minWidth: 0 }}>
          <Label truncate class="text-ink-caption">
            {strings().reviewWaiting}
          </Label>
        </View>
      </If>
    </View>
  );
}
