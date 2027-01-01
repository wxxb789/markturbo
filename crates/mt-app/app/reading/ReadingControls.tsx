import { colorScheme, createAnimatedValue, Easing, effect, reduceMotion, signal, Text, View } from "nsh";
import { Reading } from "app/native";
import { easeOut, ui, uiText } from "../ui/tokens";
import { strings } from "./bridge";

const easing = Easing.bezier(ui.easeOut[0]!, ui.easeOut[1]!, ui.easeOut[2]!, ui.easeOut[3]!);

export function ReadingControls() {
  return (
    <View style={{ flexDirection: "row", alignItems: "center", gap: ui.space2 }}>
      <Control testID="reading-edit" label={strings().editLabel} text={strings().edit} onPress={() => Reading.edit()} />
      <Control testID="reading-exit" label={strings().exitLabel} text={strings().exit} onPress={() => Reading.exit()} />
    </View>
  );
}

// Not `Pressable`: the control also follows hover and focus for its opacity.
function Control(props: { testID: string; label: string; text: string; onPress: () => void }) {
  const hovered = signal(false);
  const focused = signal(false);
  const duration = signal(ui.hoverMs);
  const opacity = createAnimatedValue(0);
  let scheme = colorScheme();
  let pressed = false;
  const hover = (over: boolean) => {
    hovered.set(over);
    if (!pressed) duration.set(ui.hoverMs);
  };
  const press = (down: boolean) => {
    pressed = down;
    duration.set(ui.pressReleaseMs);
  };
  effect(() => {
    const next = colorScheme();
    if (next !== scheme) {
      scheme = next;
      duration.set(0);
    }
  });
  effect(() => {
    const target = hovered() || focused() ? 1 : 0;
    if (reduceMotion()) opacity.set(target);
    else void opacity.timing(target, { duration: ui.hoverMs, easing });
  });
  return (
    <View
      testID={props.testID}
      role="button"
      focusable
      accessibilityLabel={props.label}
      desktop={{ windowDrag: false }}
      class="cursor-pointer transition-colors bg-room hover:bg-ink-06 active:bg-ink-16 active:transition-none"
      style={{
        flexDirection: "row",
        alignItems: "center",
        gap: ui.space2,
        paddingHorizontal: ui.space2,
        paddingVertical: ui.space1,
        opacity,
        transitionDuration: duration(),
        transitionTimingFunction: easeOut,
      }}
      onMouseEnter={() => hover(true)}
      onMouseLeave={() => hover(false)}
      onPressDown={() => press(true)}
      onPressUp={() => press(false)}
      onFocus={() => focused.set(true)}
      onBlur={() => focused.set(false)}
      onPress={props.onPress}
    >
      <Text class="text-ink-rest" style={uiText}>
        {props.text}
      </Text>
    </View>
  );
}
