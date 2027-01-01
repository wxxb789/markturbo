import { untracked, View } from "nsh";
import { Settings, type SettingsCommand } from "app/native";
import { Line } from "../ui/Line";
import { PrimaryAction } from "../ui/Quiet";
import { ui } from "../ui/tokens";
import { metrics, model, strings } from "./bridge";
import { Action, Choices, Field, Section, TextField } from "./controls";

export function Translation() {
  const opened = untracked(model);
  return (
    <Section label={strings().translation}>
      <View testID="settings-translation" style={{ gap: ui.space3 }}>
        <Field
          label={strings().targetLanguage}
          field={
            <View style={{ paddingBottom: ui.space1 - ui.hairline }}>
              <TextField
                testID="settings-target-language"
                label={strings().targetLanguage}
                value={opened.translateTo}
                placeholder={strings().targetPlaceholder}
                field="targetLanguage"
              />
            </View>
          }
          note={<Line class="text-ink-caption">{strings().targetHint}</Line>}
        />
        <View testID="settings-translation-cache" style={{ gap: ui.space2 }}>
          <Line class="text-ink-rest">{strings().cache}</Line>
          <Choices
            testID="settings-translation-cache-toggle"
            label=""
            choices={[
              {
                testID: "settings-translation-cache-on",
                label: strings().on,
                chosen: model().cacheEnabled,
                command: "cacheOn",
              },
              {
                testID: "settings-translation-cache-off",
                label: strings().off,
                chosen: !model().cacheEnabled,
                command: "cacheOff",
              },
            ]}
          />
          <Line class="text-ink-caption">{strings().cacheHint}</Line>
          <Action
            testID="settings-translation-cache-clear"
            label={strings().cacheClear}
            onPress={() => Settings.run("clearCache")}
          />
        </View>
      </View>
    </Section>
  );
}

export function LanguageRow() {
  return (
    <Choices
      testID="settings-language"
      label={strings().language}
      choices={[
        { testID: "settings-language-english", label: "English", chosen: model().language === "en", command: "english" },
        {
          testID: "settings-language-chinese",
          label: "\u7b80\u4f53\u4e2d\u6587",
          chosen: model().language === "zh",
          command: "chinese",
        },
      ]}
    />
  );
}

export function ThemeRow() {
  return (
    <View testID="settings-theme" style={{ flexDirection: "row", alignItems: "center", gap: ui.space3 }}>
      <Line class="text-ink-rest">{strings().theme}</Line>
      <Theme testID="settings-theme-system" label={strings().system} id="system" command="themeSystem" />
      <Theme testID="settings-theme-light" label={strings().light} id="light" command="themeLight" />
      <Theme testID="settings-theme-dark" label={strings().dark} id="dark" command="themeDark" />
    </View>
  );
}

function Theme(props: { testID: string; label: string; id: string; command: SettingsCommand }) {
  return (
    <View style={{ flexDirection: "row", alignItems: "center", gap: ui.space2 }}>
      <View accessible={false} style={{ flexDirection: "row" }}>
        <If when={props.id !== "dark"}>
          <Plate swatch={metrics.light} />
        </If>
        <If when={props.id !== "light"}>
          <Plate swatch={metrics.dark} />
        </If>
      </View>
      <Action
        testID={props.testID}
        label={props.label}
        chosen={model().theme === props.id}
        onPress={() => Settings.run(props.command)}
      />
    </View>
  );
}

function Plate(props: { swatch: typeof metrics.light }) {
  const bar = { width: 2, height: 8 };
  return (
    <View
      style={{
        height: 16,
        width: 20,
        backgroundColor: props.swatch.room,
        borderWidth: ui.hairline,
        borderColor: props.swatch.hairline,
        flexDirection: "row",
        alignItems: "center",
        justifyContent: "center",
        gap: 2,
      }}
    >
      <View style={{ ...bar, backgroundColor: props.swatch.ink }} />
      <View style={{ ...bar, backgroundColor: props.swatch.inkRest }} />
      <View style={{ ...bar, backgroundColor: props.swatch.inkFaint }} />
    </View>
  );
}

export function ChineseFont() {
  return (
    <Section label={strings().chineseFont}>
      <View testID="settings-cjk-font" style={{ gap: ui.space3 }}>
        <View testID="settings-cjk-font-status">
          <Line class="text-ink">{model().fontStatus}</Line>
        </View>
        <If when={model().fontDisclosure}>
          <View testID="settings-cjk-font-disclosure" style={{ maxWidth: metrics.measureWide }}>
            <Line class="text-ink-caption">{model().fontDisclosure ?? ""}</Line>
          </View>
        </If>
        <View style={{ flexDirection: "row", alignItems: "center", gap: ui.space3 }}>
          <If when={model().fontDownload}>
            <PrimaryAction
              testID="settings-cjk-font-download"
              label={strings().download}
              onPress={() => Settings.run("fontDownload")}
            />
          </If>
          <If when={model().fontRetry}>
            <PrimaryAction
              testID="settings-cjk-font-retry"
              label={strings().retry}
              onPress={() => Settings.run("fontDownload")}
            />
          </If>
          <If when={model().fontCancel}>
            <Action
              testID="settings-cjk-font-cancel"
              label={strings().cancel}
              onPress={() => Settings.run("fontCancel")}
            />
          </If>
          <If when={model().fontRemove}>
            <Action
              testID="settings-cjk-font-remove"
              label={strings().remove}
              onPress={() => Settings.run("fontRemove")}
            />
          </If>
        </View>
      </View>
    </Section>
  );
}

export function Usage() {
  return (
    <View testID="usage-counters" style={{ gap: ui.space3 }}>
      <View style={{ maxWidth: metrics.measureWide }}>
        <Line class="text-ink-caption">{strings().usageDisclosure}</Line>
      </View>
      <Choices
        testID="usage-toggle"
        label={strings().usageCounters}
        choices={[
          { testID: "usage-off", label: strings().off, chosen: !model().usageEnabled, command: "usageOff" },
          { testID: "usage-on", label: strings().on, chosen: model().usageEnabled, command: "usageOn" },
        ]}
      />
      <View testID="usage-summary">
        <Line class="text-ink">{model().usageSummary}</Line>
      </View>
      <View testID="usage-retention">
        <Line class="text-ink-caption">{strings().usageRetention}</Line>
      </View>
      <View style={{ flexDirection: "row", alignItems: "center", gap: ui.space3 }}>
        <Action
          testID="usage-inspect"
          label={model().usageOpen ? strings().usageHide : strings().usageInspect}
          onPress={() => Settings.run("usageInspect")}
        />
        <Action testID="usage-export" label={strings().usageExport} onPress={() => Settings.run("usageExport")} />
        <Action testID="usage-clear" label={strings().usageClear} danger onPress={() => Settings.run("usageClear")} />
      </View>
      <If when={model().usageOpen}>
        <View testID="usage-details">
          <Each of={model().usageLines}>{(line) => <Line class="text-ink-rest">{line()}</Line>}</Each>
        </View>
      </If>
    </View>
  );
}
