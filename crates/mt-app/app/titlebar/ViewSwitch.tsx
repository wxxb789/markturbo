import { View } from "nsh";
import { Titlebar } from "app/native";
import { colorTiming, Pressable } from "../ui/Pressable";
import { Label } from "../ui/Text";
import { ui } from "../ui/tokens";
import { model, viewTrack } from "./bridge";

export function ViewSwitch() {
  return (
    <Pressable
      testID="title-view"
      accessibilityLabel={model().viewLabel}
      disabled={!model().hasDocument}
      class="border border-transparent focus-visible:border-ink disabled:opacity-45"
      style={{
        flexDirection: "row",
        alignItems: "center",
        gap: ui.space2,
        paddingHorizontal: ui.space2,
        paddingVertical: ui.space1,
        borderWidth: ui.hairline,
      }}
      onPress={() => Titlebar.cycleView()}
    >
      <Glyph />
      <Label class="text-ink-rest group-hover:text-ink group-focus-visible:text-ink">{model().viewName}</Label>
    </Pressable>
  );
}

function Glyph() {
  const bounds = ui.viewGlyphW - 2 * ui.hairline;
  return (
    <View
      testID="title-view-glyph"
      class="relative overflow-hidden transition-colors border-ink-rest group-hover:border-ink group-focus-visible:border-ink"
      style={{ ...colorTiming(), width: ui.viewGlyphW, height: ui.viewGlyphH, borderWidth: ui.hairline }}
    >
      <Each of={[1, 2]}>
        {(segment) => (
          <View
            class="absolute bg-hairline"
            style={{ left: (bounds * segment()) / 3, top: 0, bottom: 0, width: ui.hairline }}
          />
        )}
      </Each>
      <View
        testID="title-view-fill"
        class="absolute bg-ink-24"
        style={{ left: 0, top: 0, bottom: 0, width: bounds * viewTrack() }}
      />
      <View
        testID="title-view-needle"
        class="absolute bg-ink"
        style={{
          left: Math.min(Math.max(bounds * viewTrack() - ui.viewNeedleW / 2, 0), bounds - ui.viewNeedleW),
          top: 0,
          bottom: 0,
          width: ui.viewNeedleW,
        }}
      />
    </View>
  );
}
