import { signal, Text, untracked, View } from "nsh";
import { Welcome, type WelcomeRecent } from "app/native";
import { Line } from "../ui/Line";
import { Pressable } from "../ui/Pressable";
import { QuietAction } from "../ui/Quiet";
import { ui, uiText } from "../ui/tokens";
import { metrics, model, strings } from "./bridge";

export function Recents() {
  return (
    <View testID="welcome-recents" style={{ gap: ui.space1, paddingTop: metrics.space5 }}>
      <View testID="welcome-recents-title">
        <Line class="text-ink-caption">{strings().recent}</Line>
      </View>
      <Each of={model().recents} key={(recent: WelcomeRecent) => recent.path}>
        {(recent, index) => <Row recent={recent()} index={index()} />}
      </Each>
    </View>
  );
}

function Row(props: { recent: WelcomeRecent; index: number }) {
  const position = untracked(() => props.index);
  const vanished = signal(false);
  const missing = () => props.recent.missing || vanished();
  const open = async () => {
    if (!(await Welcome.openRecent(props.recent.path))) vanished.set(true);
  };
  return (
    <View testID="welcome-recent-row" style={{ flexDirection: "row", alignItems: "center" }}>
      <Pressable
        testID="welcome-recent"
        accessibilityLabel={missing() ? props.recent.missingLabel : props.recent.label}
        disabled={missing()}
        class="hover:text-ink focus-visible:text-ink focus-visible:underline"
        style={{
          flexDirection: "row",
          alignItems: "center",
          gap: ui.space2,
          paddingLeft: ui.space3,
          paddingVertical: ui.space1,
        }}
        onPress={() => void open()}
      >
        <Text class="text-ink-caption" style={uiText}>
          {props.recent.kind}
        </Text>
        <Text class={missing() ? "text-ink-caption" : "text-ink-rest"} style={{ ...uiText, numberOfLines: 1 }}>
          {props.recent.name}
        </Text>
      </Pressable>
      <If when={missing()}>
        <View style={{ paddingRight: ui.space3 }}>
          <QuietAction
            testID={`welcome-recent-remove-${position}`}
            label={strings().missingRemove}
            onPress={() => Welcome.removeRecent(props.recent.path)}
          />
        </View>
      </If>
    </View>
  );
}
