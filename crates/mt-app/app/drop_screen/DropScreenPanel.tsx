import { computed, createAnimatedValue, Easing, effect, reduceMotion, signal, Text, View, windowSize } from "nsh";
import { Line } from "../ui/Line";
import { ui } from "../ui/tokens";
import { metrics, model } from "./bridge";

const SCREEN_W = 320;
const easing = Easing.bezier(ui.easeOut[0]!, ui.easeOut[1]!, ui.easeOut[2]!, ui.easeOut[3]!);

export function DropScreenPanel() {
  const visible = signal(false);
  const offset = createAnimatedValue(0);
  const opacity = createAnimatedValue(0);
  const open = computed(() => model().open);
  let shown = false;
  let generation = 0;
  let up = false;
  effect(() => {
    const isOpen = open();
    const reduced = reduceMotion();
    const started = ++generation;
    if (isOpen) {
      up = true;
      visible.set(true);
      if (reduced) {
        void opacity.timing(1, { duration: ui.reducedCrossfadeMs, easing });
      } else {
        if (!shown) {
          shown = true;
          offset.set(SCREEN_W);
        }
        void opacity.timing(1, { duration: metrics.enterMs, easing });
        void offset.timing(0, { duration: metrics.enterMs, easing });
      }
    } else if (reduced) {
      opacity.set(0);
      up = false;
      visible.set(false);
    } else if (up) {
      void opacity.timing(0, { duration: metrics.exitMs, easing }).then(({ finished }) => {
        if (finished && started === generation) {
          up = false;
          visible.set(false);
        }
      });
      void offset.timing(SCREEN_W, { duration: metrics.exitMs, easing });
    }
  });
  return (
    <If when={visible()}>
      <View
        testID="drop-screen"
        class="absolute bg-shoji-paper border-ink-caption"
        style={{
          top: 0,
          height: windowSize().height,
          right: 0,
          width: SCREEN_W,
          pointerEvents: "none",
          borderWidth: ui.hairline,
          paddingHorizontal: metrics.space5,
          paddingVertical: ui.space4,
          justifyContent: "center",
          gap: ui.space2,
          translate: offset,
          opacity,
        }}
      >
        <Text
          testID="drop-screen-title"
          class="text-ink"
          style={{ fontFamily: ui.fontMedium, fontSize: metrics.typeSource, lineHeight: metrics.typeSourceLine }}
        >
          {model().title}
        </Text>
        <View testID="drop-screen-hint">
          <Line class="text-ink-rest">{model().hint}</Line>
        </View>
      </View>
    </If>
  );
}
