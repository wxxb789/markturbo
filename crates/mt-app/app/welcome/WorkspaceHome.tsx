import { Text, View } from "nsh";
import { Welcome, type WelcomeFile } from "app/native";
import { Line } from "../ui/Line";
import { Pressable } from "../ui/Pressable";
import { ui, uiText } from "../ui/tokens";
import { metrics, model, strings } from "./bridge";

export function WorkspaceHome() {
  return (
    <View testID="workspace-home" class="w-full" style={{ gap: ui.space1, paddingTop: metrics.space5 }}>
      <View testID="workspace-home-name" style={{ paddingBottom: ui.space2 }}>
        <Line class="text-ink">{model().workspaceName}</Line>
      </View>
      <Each of={model().files} key={(file: WelcomeFile) => file.path}>
        {(file) => (
          <Pressable
            testID="workspace-home-file"
            accessibilityLabel={file().label}
            class="hover:text-ink focus-visible:text-ink focus-visible:underline"
            style={{ paddingLeft: ui.space3, paddingVertical: ui.space1 }}
            onPress={() => Welcome.openFile(file().path)}
          >
            <Text class="text-ink-rest" style={{ ...uiText, numberOfLines: 1 }}>
              {file().label}
            </Text>
          </Pressable>
        )}
      </Each>
      <If when={model().files.length === 0}>
        <View testID="workspace-home-empty">
          <Line class="text-ink-caption">{strings().noFiles}</Line>
        </View>
      </If>
      <View style={{ paddingTop: metrics.space6 }}>
        <View testID="workspace-home-find">
          <Line class="text-ink-caption">{strings().findAFile}</Line>
        </View>
      </View>
    </View>
  );
}
