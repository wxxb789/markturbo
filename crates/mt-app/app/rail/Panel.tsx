import { Scroll, View, type Accessor } from "nsh";
import { Sidebar, type SidebarTab } from "app/native";
import { ArtifactsSection } from "../artifacts/Section";
import { Line } from "../ui/Line";
import { ui } from "../ui/tokens";
import { model, sizes, strings, tabs } from "./bridge";
import { FileLine } from "./FileLine";
import { Tree } from "./Tree";

export function Panel() {
  return (
    <View
      testID="sidebar-panel"
      role="group"
      class="absolute bg-room"
      style={{
        width: sizes.sidebarW,
        top: 0,
        bottom: 0,
        left: 0,
        translate: [model().panelX, 0],
        opacity: model().panelOpacity,
        pointerEvents: model().open ? "auto" : "none",
      }}
    >
      <Scroll class="bg-afterimage-plate" style={{ width: "100%", height: "100%", flexDirection: "column" }}>
        <View
          style={{
            width: "100%",
            flexDirection: "column",
            paddingTop: ui.space4,
            paddingHorizontal: ui.space3,
            paddingBottom: ui.space3,
            gap: ui.space3,
          }}
        >
          <If when={tabs().outside.length > 0}>
            <View testID="sidebar-outside" style={{ width: "100%", flexDirection: "column" }}>
              <Heading text={strings().outsideFolder} />
              <Rows of={tabs().outside} />
            </View>
          </If>
          <If when={tabs().unlisted.length > 0}>
            <View testID="sidebar-unlisted" style={{ width: "100%", flexDirection: "column" }}>
              <Heading text={strings().unlistedFiles} />
              <Rows of={tabs().unlisted} />
            </View>
          </If>
          <ArtifactsSection />
          <Tree />
        </View>
      </Scroll>
    </View>
  );
}

function Heading(props: { text: string }) {
  return (
    <View style={{ paddingHorizontal: ui.space2, paddingBottom: ui.space1 }}>
      <Line class="text-ink-caption">{props.text}</Line>
    </View>
  );
}

function Rows(props: { of: SidebarTab[] }) {
  return (
    <Each of={props.of} key={(tab) => tab.id}>
      {(tab: Accessor<SidebarTab>) => (
        <FileLine
          testID="sidebar-outside-row"
          depth={0}
          tab={tab()}
          title={tab().title}
          folder={tab().folder ?? undefined}
          onPress={() => Sidebar.activate(tab().id, true)}
        />
      )}
    </Each>
  );
}
