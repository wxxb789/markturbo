import { View } from "nsh";
import { model } from "./bridge";
import { Palette } from "./Palette";
import { Panel } from "./Panel";
import { Strip } from "./Strip";
import { ui } from "../ui/tokens";

export function RailSurface() {
  return (
    <View
      testID="sidebar"
      class="relative bg-room"
      style={{
        display: model().fullscreen && !model().paletteOpen ? "none" : "flex",
        width: "100%",
        height: "100%",
      }}
    >
      <View
        testID="sidebar-panel-clip"
        class="absolute overflow-hidden"
        style={{
          display: model().fullscreen ? "none" : "flex",
          top: 0,
          bottom: 0,
          left: model().narrow ? ui.railW : 0,
          width: model().clipWidth,
          pointerEvents: "box-none",
        }}
      >
        <If when={model().panelShown}>
          <Panel />
        </If>
      </View>
      <If when={model().stripShown}>
        <Strip />
      </If>
      <If when={model().paletteOpen}>
        <Palette />
      </If>
    </View>
  );
}
