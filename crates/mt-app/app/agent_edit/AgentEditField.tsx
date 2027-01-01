import { Text, View, windowSize } from "nsh";
import { AgentEdit, AgentEditDiff } from "app/native";
import { Kbd } from "../ui/Kbd";
import { Line } from "../ui/Line";
import { PrimaryAction, QuietAction } from "../ui/Quiet";
import { ui, uiText } from "../ui/tokens";
import { metrics, model, strings } from "./bridge";
import { PromptBar } from "./PromptBar";

export function AgentEditField() {
  return (
    <View
      testID="agent-edit-field"
      class="w-full"
      style={{
        height: Math.max(windowSize().height - ui.titleRowH - metrics.space5, 0),
        flexShrink: 1,
        minHeight: 0,
        gap: ui.space3,
      }}
    >
      <View style={{ flexDirection: "row", alignItems: "center", gap: ui.space3 }}>
        <Text class="text-ink" style={{ ...uiText, fontFamily: ui.fontMedium, fontWeight: ui.weightMedium }}>
          {strings().title}
        </Text>
        <View class="flex-1" />
        <QuietAction testID="agent-edit-close" label={strings().close} onPress={() => AgentEdit.dismiss()} />
      </View>
      <If when={model().status != null}>
        <Status />
      </If>
      <If when={model().waiting}>
        <View testID="agent-edit-busy" style={{ flexDirection: "row", alignItems: "center", gap: ui.space3 }}>
          <Line class="text-ink-rest">{strings().waiting}</Line>
          <QuietAction testID="agent-edit-cancel" label={strings().cancel} onPress={() => AgentEdit.cancel()} />
          <Kbd>Esc</Kbd>
        </View>
      </If>
      <If when={model().bar}>
        <PromptBar />
      </If>
      <If when={model().proposal}>
        <View testID="agent-edit-proposal" style={{ gap: ui.space2 }}>
          <AgentEditDiff />
          <View style={{ flexDirection: "row", alignItems: "center", gap: ui.space3 }}>
            <PrimaryAction testID="agent-edit-accept" label={strings().accept} onPress={() => AgentEdit.accept()} />
            <QuietAction testID="agent-edit-reject" label={strings().reject} onPress={() => AgentEdit.reject()} />
          </View>
        </View>
      </If>
      <If when={model().proposal}>
        <Hints />
      </If>
    </View>
  );
}

function Status() {
  return (
    <View testID="agent-edit-status" class="w-full" style={{ flexDirection: "row", alignItems: "center", minWidth: 0 }}>
      <Text class={model().statusError ? "text-danger" : "text-ink-rest"} style={{ ...uiText, flex: 1, minWidth: 0 }}>
        {model().status}
      </Text>
    </View>
  );
}

function Hints() {
  return (
    <View
      testID="agent-edit-hints"
      style={{ flexDirection: "row", flexWrap: "wrap", alignItems: "center", gap: ui.space2 }}
    >
      <Kbd>A</Kbd>
      <View testID="agent-edit-hint-accept">
        <Line class="text-ink-caption">{strings().acceptHint}</Line>
      </View>
      <Kbd>R</Kbd>
      <View testID="agent-edit-hint-reject">
        <Line class="text-ink-caption">{strings().rejectHint}</Line>
      </View>
      <Kbd>Esc</Kbd>
      <View testID="agent-edit-hint-dismiss">
        <Line class="text-ink-caption">{strings().dismissHint}</Line>
      </View>
    </View>
  );
}
