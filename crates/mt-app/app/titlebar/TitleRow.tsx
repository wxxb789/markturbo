import { View, windowSize } from "nsh";
import { currentWindow } from "nsh/desktop";
import { Titlebar } from "app/native";
import { Action } from "../ui/Action";
import { Pressable } from "../ui/Pressable";
import { Label } from "../ui/Text";
import { ui } from "../ui/tokens";
import { model, strings } from "./bridge";
import { Menu } from "./Menu";
import { ViewSwitch } from "./ViewSwitch";

export function TitleRow() {
  const window = currentWindow();
  const caption = () => window.titleBar();
  return (
    <View
      testID="title-row"
      class="relative w-full bg-room"
      desktop={{ windowDrag: true }}
      style={{
        display: model().hidden ? "none" : "flex",
        flexDirection: "row",
        alignItems: "center",
        zIndex: 5,
        gap: ui.space3,
        height: Math.max(ui.titleRowH, caption().height),
        paddingLeft: Math.max(ui.railW + ui.columnGap, caption().left + ui.space3),
        paddingRight: caption().right + ui.space3,
      }}
    >
      <If when={model().menuOpen}>
        <View
          testID="title-menu-scrim"
          focusable={false}
          class="absolute"
          style={{
            top: 0,
            left: 0,
            width: model().scrimWidth,
            height: windowSize().height,
            pointerEvents: model().menuOpen ? "auto" : "none",
          }}
          onPress={() => Titlebar.closeMenu()}
        />
      </If>
      <If when={model().hasDocument}>
        <FileName />
      </If>
      <View class="flex-1" />
      <ViewSwitch />
      <Review />
      <View testID="title-menu-anchor" class="relative">
        <Action
          testID="title-settings"
          label={strings().settings}
          accessibilityState={{ expanded: model().menuOpen, hasPopup: true }}
          onPress={() => Titlebar.toggleMenu()}
        />
        <Menu />
      </View>
    </View>
  );
}

function FileName() {
  return (
    <Pressable
      testID="title-file"
      accessibilityLabel={model().fileLabel}
      style={{ flexDirection: "row", alignItems: "center", gap: ui.space2, flexShrink: 1, minWidth: 0 }}
      onPress={() => Titlebar.showContext()}
    >
      <Label class="text-ink-caption group-hover:text-ink-rest group-focus-visible:text-ink-rest">
        {model().folder}
      </Label>
      <Label
        testID="title-file-name"
        truncate
        class="text-ink-rest group-hover:text-ink group-hover:underline group-focus-visible:text-ink group-focus-visible:underline"
      >
        {model().title}
      </Label>
      <If when={model().dirty}>
        <Label testID="title-dirty" class="text-ink">
          {"\u25CF"}
        </Label>
      </If>
    </Pressable>
  );
}

function Review() {
  return (
    <View style={{ flexDirection: "row", alignItems: "center", gap: ui.space2 }}>
      <Action
        testID="title-review"
        label={strings().review}
        strong
        disabled={!model().reviewEnabled}
        description={model().reviewDescription ?? undefined}
        onPress={() => Titlebar.review()}
      />
      <If when={model().reviewWaiting}>
        <View testID="title-review-wait" style={{ flexShrink: 1, minWidth: 0 }}>
          <Label truncate class="text-ink-caption">
            {strings().reviewWaiting}
          </Label>
        </View>
      </If>
    </View>
  );
}
