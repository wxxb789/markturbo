import { createAnimatedValue, Easing, effect, reduceMotion, signal, Text, View, type Accessor } from "nsh";
import { Sidebar, type SidebarTab } from "app/native";
import { ui, uiText } from "../ui/tokens";
import { model, sizes, tabs } from "./bridge";
import { feedback, plate } from "./feedback";

const easing = Easing.bezier(ui.easeOut[0]!, ui.easeOut[1]!, ui.easeOut[2]!, ui.easeOut[3]!);

export function Strip() {
  return (
    <View
      testID="sidebar-strip"
      role="group"
      class="absolute"
      style={{
        display: model().fullscreen ? "none" : "flex",
        top: 0,
        left: 0,
        width: ui.railW,
        paddingTop: ui.space4,
        flexDirection: "column",
        opacity: model().stripOpacity,
        pointerEvents: model().open ? "none" : "box-none",
      }}
    >
      <Each of={tabs().all} key={(tab) => tab.id}>
        {(tab) => <Tick tab={tab} />}
      </Each>
    </View>
  );
}

function Tick(props: { tab: Accessor<SidebarTab> }) {
  const hover = signal(false);
  const opacity = createAnimatedValue(0);
  const shift = createAnimatedValue(-sizes.tickLabelShift);
  effect(() => {
    const hovered = hover();
    const reduced = reduceMotion();
    void opacity.timing(hovered ? 1 : 0, {
      duration: reduced ? ui.reducedCrossfadeMs : ui.hoverMs,
      easing,
    });
    if (reduced) shift.set(0);
    else void shift.timing(hovered ? 0 : -sizes.tickLabelShift, { duration: sizes.widenMs, easing });
  });
  const press = feedback();
  const strong = () => props.tab().active || hover();
  return (
    <View
      testID="rail-file-row"
      role="button"
      accessibilityLabel={props.tab().title}
      disabled={model().open}
      focusable={!model().open}
      class={`group cursor-pointer border border-transparent focus-visible:border-ink ${plate}`}
      style={{
        ...press.timing(),
        borderWidth: ui.hairline,
        position: "relative",
        flexDirection: "row",
        alignItems: "center",
        width: ui.railW,
        height: ui.space4,
        paddingLeft: sizes.tickInset,
      }}
      onMouseEnter={() => {
        press.events.onMouseEnter();
        hover.set(true);
      }}
      onMouseLeave={() => {
        press.events.onMouseLeave();
        hover.set(false);
      }}
      onPressDown={press.events.onPressDown}
      onPressUp={press.events.onPressUp}
      onPress={() => Sidebar.activate(props.tab().id, false)}
    >
      <View
        class={strong() ? "bg-ink" : "bg-ink-rest-45"}
        style={{ width: sizes.tickW, height: strong() ? sizes.markW : sizes.tickH }}
      />
      <View
        testID="sidebar-tick-label"
        class="absolute bg-room"
        style={{
          left: sizes.tickLabelX,
          top: ui.space1,
          pointerEvents: "none",
          opacity,
          transform: [{ translateX: shift }],
        }}
      >
        <View class="bg-afterimage-plate" style={{ paddingHorizontal: ui.space2 }}>
          <Text class="text-ink" style={{ ...uiText, numberOfLines: 1 }}>
            {props.tab().title}
          </Text>
        </View>
      </View>
      <If when={props.tab().dirty}>
        <View
          testID="rail-dirty"
          class="absolute bg-ink"
          style={{ right: sizes.tickInset, top: ui.space2, width: sizes.tickW, height: sizes.tickW }}
        />
      </If>
    </View>
  );
}
