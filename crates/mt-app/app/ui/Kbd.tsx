import { Text, View } from "nsh";
import { ui } from "./tokens";

export function Kbd(props: { children: string }) {
  return (
    <View class="border-ink-caption" style={{ paddingHorizontal: ui.space1, borderWidth: ui.hairline }}>
      <Text class="text-ink" style={{ fontFamily: ui.fontSource, fontSize: 11, lineHeight: 16 }}>
        {props.children}
      </Text>
    </View>
  );
}
