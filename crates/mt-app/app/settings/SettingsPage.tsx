import { Scroll, Text, View } from "nsh";
import { Settings } from "app/native";
import { StatusLine } from "../notices/StatusLine";
import { ui, uiText } from "../ui/tokens";
import { metrics, model, strings } from "./bridge";
import { Action } from "./controls";
import { Credential, Endpoint } from "./Endpoint";
import { ChineseFont, LanguageRow, ThemeRow, Translation, Usage } from "./Preferences";

export function SettingsPage() {
  return (
    <View
      class="w-full flex-1"
      style={{
        minHeight: 0,
        paddingLeft: ui.railW + ui.columnGap,
        paddingRight: metrics.space5,
        paddingTop: ui.space4,
        paddingBottom: ui.space4,
      }}
    >
      <View
        testID="settings-header"
        class="w-full"
        style={{
          maxWidth: metrics.measureNarrow,
          minHeight: metrics.headerH,
          flexDirection: "row",
          alignItems: "center",
        }}
      >
        <Text
          class="text-ink"
          style={{
            fontFamily: ui.fontUi,
            fontWeight: ui.weightMedium,
            fontSize: metrics.typePreview,
            lineHeight: metrics.typePreviewLine,
          }}
        >
          {strings().title}
        </Text>
        <View class="flex-1" />
        <Action testID="settings-close" label={strings().close} onPress={() => Settings.run("close")} />
      </View>
      <View class="w-full border-hairline" style={{ height: ui.space3, borderBottomWidth: ui.hairline }} />
      <Scroll testID="settings-scroll" class="w-full flex-1" style={{ minHeight: 0, paddingTop: ui.space3 }}>
        <View testID="settings-content" class="w-full" style={{ maxWidth: metrics.measureWide, gap: ui.space4 }}>
          <Endpoint />
          <Credential />
          <Translation />
          <LanguageRow />
          <ThemeRow />
          <ChineseFont />
          <Usage />
        </View>
      </Scroll>
      <View testID="settings-notice" style={{ minHeight: ui.space3 + ui.typeUiLine }}>
        <If when={model().notice}>
          <View style={{ paddingTop: ui.space3 }}>
            <Text class={model().noticeError ? "text-danger" : "text-ink-rest"} style={uiText}>
              {model().notice}
            </Text>
          </View>
        </If>
      </View>
      <StatusLine surface="settings" />
    </View>
  );
}
