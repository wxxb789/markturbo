import { effect, signal, Text, View, type ViewRef } from "nsh";
import { Welcome } from "app/native";
import { Line } from "../ui/Line";
import { Pressable } from "../ui/Pressable";
import { QuietAction } from "../ui/Quiet";
import { ui, uiText } from "../ui/tokens";
import { metrics, model, strings } from "./bridge";
import { Recents } from "./Recents";

export function Start() {
  return (
    <View testID="welcome" class="w-full" style={{ paddingTop: ui.space3 }}>
      <View style={{ alignItems: "flex-start", gap: ui.space3, paddingTop: metrics.space5 }}>
        <OpenFolder />
        <QuietAction testID="welcome-new-file" label={strings().newFile} onPress={() => Welcome.newFile()} />
        <QuietAction testID="welcome-paste" label={strings().paste} onPress={() => Welcome.paste()} />
        <If when={model().sampleAvailable}>
          <QuietAction testID="welcome-open-sample" label={strings().openSample} onPress={() => Welcome.openSample()} />
        </If>
      </View>
      <If when={model().recents.length > 0}>
        <Recents />
      </If>
      <View style={{ paddingTop: metrics.space6 }}>
        <View testID="welcome-local-only">
          <Line class="text-ink-caption">{strings().staysOnThisDevice}</Line>
        </View>
      </View>
    </View>
  );
}

function OpenFolder() {
  const node = signal<ViewRef>();
  effect(() => node()?.focus());
  return (
    <Pressable
      ref={(view: ViewRef) => node.set(view)}
      testID="welcome-open-folder"
      accessibilityLabel={strings().openFolder}
      class="border-ink-caption hover:border-ink focus-visible:border-ink"
      style={{ paddingHorizontal: ui.space3, paddingVertical: ui.space2, borderWidth: ui.hairline }}
      onPress={() => Welcome.chooseFolder()}
    >
      <Text class="text-ink" style={uiText}>
        {strings().openFolder}
      </Text>
    </Pressable>
  );
}
