import { colorScheme, effect, signal, untracked } from "nsh";
import { easeOut, ui } from "../ui/tokens";

export const plate = "transition-colors hover:bg-ink-06 active:bg-ink-16 active:transition-none";

/** A row's press timing. It snaps when `snap` or the theme changes. */
export function feedback(snap?: () => unknown) {
  const duration = signal(ui.hoverMs);
  let last = untracked(() => snap?.());
  let scheme = untracked(colorScheme);
  let pressed = false;
  effect(() => {
    const next = snap?.();
    const nextScheme = colorScheme();
    if (next !== last || nextScheme !== scheme) {
      last = next;
      scheme = nextScheme;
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
  return {
    timing: () => ({ transitionDuration: duration(), transitionTimingFunction: easeOut }),
    events: {
      onMouseEnter: hover,
      onMouseLeave: hover,
      onPressDown: () => press(true),
      onPressUp: () => press(false),
    },
  };
}
