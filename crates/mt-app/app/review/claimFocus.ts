import { effect, signal, type ViewRef } from "nsh";
import { Review } from "app/native";
import { focus } from "./bridge";

/** A ref callback for the control that takes the keyboard when `wanted` is asked for. */
export function claimFocus(wanted: () => string) {
  const node = signal<ViewRef>();
  effect(() => {
    const target = node();
    const token = wanted();
    if (!target || focus().token !== token) return;
    void Review.claimFocus(token).then((claimed) => {
      if (claimed) setTimeout(() => target.focus(), 0);
    });
  });
  return (next: ViewRef) => node.set(next);
}
