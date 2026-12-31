import { colorScheme, context, effect, signal, split, View, type Accessor, type JSX, type ViewProps } from "nsh";
import { easeOut, ui } from "./tokens";

const Timing = context<Accessor<number>>(() => 0);

export function colorTiming() {
  const duration = Timing();
  return { transitionDuration: duration(), transitionTimingFunction: easeOut };
}

export type PressableProps = Omit<ViewProps, "class" | "style"> & {
  class?: string;
  style?: Exclude<ViewProps["style"], readonly unknown[]>;
  children?: JSX.Element;
};

export function Pressable(props: PressableProps) {
  const [own, rest] = split(props, ["class", "style", "children"]);
  const duration = signal(ui.hoverMs);
  let scheme = colorScheme();
  let pressed = false;
  effect(() => {
    const next = colorScheme();
    if (next !== scheme) {
      scheme = next;
      duration.set(0);
    }
  });
  const hover = () => {
    if (!pressed) duration.set(ui.hoverMs);
  };
  const press = (down: boolean) => {
    pressed = down;
    duration.set(ui.pressReleaseMs);
  };
  return (
    <View
      role="button"
      desktop={{ windowDrag: false }}
      {...rest}
      class={`group cursor-pointer transition-colors hover:bg-ink-06 active:bg-ink-16 active:transition-none ${own.class ?? ""}`}
      style={{ transitionDuration: duration(), transitionTimingFunction: easeOut, ...(own.style as object) }}
      onMouseEnter={hover}
      onMouseLeave={hover}
      onPressDown={() => press(true)}
      onPressUp={() => press(false)}
    >
      <Timing.Provider value={duration}>{own.children}</Timing.Provider>
    </View>
  );
}
