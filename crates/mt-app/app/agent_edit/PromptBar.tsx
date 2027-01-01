import { View } from "nsh";
import { Input } from "nsh/base";
import { AgentEdit } from "app/native";
import { Line } from "../ui/Line";
import { PrimaryAction, QuietAction } from "../ui/Quiet";
import { ui } from "../ui/tokens";
import { instruction, metrics, model, strings } from "./bridge";

export function PromptBar() {
  return (
    <View testID="agent-edit-bar" style={{ gap: ui.space2 }}>
      <View
        testID="agent-edit-actions"
        style={{ flexDirection: "row", flexWrap: "wrap", alignItems: "center", gap: ui.space3 }}
      >
        <QuietAction testID="agent-edit-tighten" label={strings().tighten} onPress={() => AgentEdit.run("tighten")} />
        <QuietAction testID="agent-edit-rewrite" label={strings().rewrite} onPress={() => AgentEdit.run("rewrite")} />
        <QuietAction
          testID="agent-edit-translate"
          label={strings().translate}
          onPress={() => AgentEdit.run("translate")}
        />
        <QuietAction
          testID="agent-edit-context"
          label={model().includeContext ? strings().includeOn : strings().includeOff}
          onPress={() => AgentEdit.toggleContext()}
        />
      </View>
      <View>
        <Input
          testID="agent-edit-instruction"
          accessibilityLabel={strings().instruction}
          value={instruction()}
          autoCorrect={false}
          placeholder={strings().instructionHint}
          class="w-full"
          style={{
            fontFamily: metrics.fontInput,
            fontSize: ui.typeUi,
            height: ui.typeUiLine - ui.hairline,
            backgroundColor: "transparent",
          }}
          onChange={({ value }) => AgentEdit.setInstruction(value)}
        />
        <View class="w-full bg-hairline" style={{ height: ui.hairline }} />
      </View>
      <View
        testID="agent-edit-run-row"
        style={{ flexDirection: "row", flexWrap: "wrap", alignItems: "center", gap: ui.space2 }}
      >
        <PrimaryAction testID="agent-edit-run" label={strings().run} onPress={() => AgentEdit.run("custom")} />
        <View testID="agent-edit-scope-hint">
          <Line class="text-ink-caption">{strings().scopeHint}</Line>
        </View>
      </View>
    </View>
  );
}
