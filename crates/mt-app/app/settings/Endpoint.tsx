import { Text, untracked, View, type ViewRef } from "nsh";
import { CredentialField, Settings } from "app/native";
import { Line } from "../ui/Line";
import { ui, uiText } from "../ui/tokens";
import { metrics, model, strings } from "./bridge";
import { Action, Choices, Field, Section, TextField } from "./controls";

export function Endpoint() {
  const opened = untracked(model);
  const provider = (testID: string, label: string, id: string) => ({ testID, label, chosen: model().provider === id });
  return (
    <Section label={strings().endpoint}>
      <View testID="settings-endpoint" style={{ gap: ui.space3 }}>
        <Choices
          testID="settings-provider"
          label={strings().provider}
          choices={[
            { ...provider("settings-provider-best", strings().providerBest, ""), command: "providerBest" },
            {
              ...provider("settings-provider-anthropic", strings().providerAnthropic, "anthropic"),
              command: "providerAnthropic",
            },
            {
              ...provider("settings-provider-openai-chat", strings().providerOpenAiChat, "openai-chat"),
              command: "providerOpenAiChat",
            },
            {
              ...provider("settings-provider-openai-responses", strings().providerOpenAiResponses, "openai-responses"),
              command: "providerOpenAiResponses",
            },
          ]}
        />
        <View style={{ maxWidth: metrics.measureWide, minHeight: 2 * ui.typeUiLine }}>
          <Line class="text-ink-caption">{strings().providerHelp}</Line>
        </View>
        <Field
          label={strings().baseUrl}
          field={
            <TextField
              testID="settings-base-url"
              label={strings().baseUrl}
              value={opened.baseUrl}
              placeholder={strings().wireDefault}
              field="baseUrl"
            />
          }
          note={
            <Text
              testID="settings-base-url-note"
              class={model().baseUrlError ? "text-danger" : "text-ink-caption"}
              style={uiText}
            >
              {model().baseUrlNote}
            </Text>
          }
        />
        <Field
          label={strings().model}
          field={
            <View style={{ paddingBottom: ui.space1 - ui.hairline }}>
              <TextField
                testID="settings-model"
                label={strings().model}
                value={opened.modelName}
                placeholder={strings().wireDefault}
                field="model"
              />
            </View>
          }
          note={
            <View style={{ minHeight: 2 * ui.typeUiLine }}>
              <Line class="text-ink-caption">{strings().modelHelp}</Line>
            </View>
          }
        />
      </View>
    </Section>
  );
}

export function Credential() {
  let store: ViewRef | undefined;
  const remove = async () => {
    if (await Settings.removeCredential()) store?.focus();
  };
  return (
    <Section label={strings().credential}>
      <View testID="settings-credential" style={{ gap: ui.space3 }}>
        <Text
          testID="settings-credential-status"
          class={model().credentialFailed ? "text-danger" : "text-ink-rest"}
          style={{ ...uiText, minHeight: model().credentialTall ? 2 * ui.typeUiLine : ui.typeUiLine }}
        >
          {model().credentialStatus}
        </Text>
        <CredentialField />
        <View style={{ flexDirection: "row", alignItems: "center", gap: ui.space3 }}>
          <If when={model().storeSupported}>
            <Action
              testID="settings-credential-store"
              label={model().credentialStored ? strings().replace : strings().store}
              disabled={!model().credentialReady}
              ref={(node) => (store = node)}
              onPress={() => Settings.storeCredential(false)}
            />
          </If>
          <Action
            testID="settings-credential-session"
            label={strings().session}
            disabled={!model().credentialReady}
            onPress={() => Settings.storeCredential(true)}
          />
          <If when={model().credentialRemovable}>
            <Action testID="settings-credential-remove" label={strings().remove} danger onPress={remove} />
          </If>
        </View>
      </View>
    </Section>
  );
}
