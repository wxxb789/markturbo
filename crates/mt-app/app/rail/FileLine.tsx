import { Text, View } from "nsh";
import { Sidebar, type SidebarTab } from "app/native";
import { ui, uiText } from "../ui/tokens";
import { model, sizes, strings } from "./bridge";
import { feedback, plate } from "./feedback";

export const rowName = "transition-colors group-hover:text-ink group-focus-visible:text-ink truncate";

export function indentation(depth: number) {
  return ui.space2 + depth * sizes.markW;
}

export const markSlot = () => ({
  width: sizes.markW,
  height: sizes.markW,
  flexShrink: 0,
  flexDirection: "row" as const,
  alignItems: "center" as const,
  justifyContent: "center" as const,
});

type FileLineProps = {
  testID: string;
  depth: number;
  tab: SidebarTab | undefined;
  title: string;
  folder?: string;
  onPress: () => void;
};

export function FileLine(props: FileLineProps) {
  const selected = () => props.tab?.active ?? false;
  const press = feedback(selected);
  const height = () => (props.folder === undefined ? sizes.rowH : sizes.rowH + ui.typeUiLine);
  return (
    <View
      class="group"
      style={{ width: "100%", minHeight: height(), flexDirection: "row", alignItems: "center", paddingRight: ui.space2 }}
    >
      <View
        testID={props.testID}
        role="button"
        accessibilityLabel={props.title}
        accessibilityState={{ selected: selected() }}
        disabled={!model().open}
        focusable={model().open}
        class={`group cursor-pointer border border-transparent focus-visible:border-ink ${plate}`}
        style={{
          ...press.timing(),
          borderWidth: ui.hairline,
          flexDirection: "row",
          alignItems: "center",
          minHeight: height(),
          flex: 1,
          minWidth: 0,
          paddingLeft: indentation(props.depth),
          gap: ui.space2,
        }}
        {...press.events}
        onPress={props.onPress}
      >
        <View style={markSlot()}>
          <If when={props.tab}>
            <View
              testID="sidebar-tree-open"
              class={selected() ? "bg-ink" : "bg-ink-rest-45"}
              style={{ width: sizes.dot, height: sizes.dot, borderRadius: sizes.dot / 2 }}
            />
          </If>
        </View>
        <View style={{ minWidth: 0, flex: 1, flexDirection: "column" }}>
          <Text class={`${rowName} ${selected() ? "text-ink" : "text-ink-rest"}`} style={{ ...uiText, ...press.timing() }}>
            {props.title}
          </Text>
          <If when={props.folder !== undefined}>
            <Text class="text-ink-caption truncate" style={{ fontFamily: ui.fontUi, fontSize: sizes.caption }}>
              {props.folder}
            </Text>
          </If>
        </View>
      </View>
      <If when={props.tab?.dirty}>
        <View
          testID="rail-dirty"
          class="bg-ink"
          style={{ width: sizes.dot, height: sizes.dot, marginRight: ui.space2, borderRadius: sizes.dot / 2 }}
        />
      </If>
      <If when={props.tab}>
        <View
          testID="rail-close"
          role="button"
          accessibilityLabel={`${strings().close} ${props.title}`}
          disabled={!model().open}
          focusable={model().open}
          class="group cursor-pointer border border-transparent opacity-0 group-hover:opacity-100 focus-visible:opacity-100 focus-visible:border-ink hover:bg-ink-06 active:bg-ink-16 transition-all active:transition-none"
          style={{
            ...press.timing(),
            borderWidth: ui.hairline,
            flexDirection: "row",
            alignItems: "center",
            justifyContent: "center",
            width: ui.space3,
            height: ui.space3,
            flexShrink: 0,
          }}
          {...press.events}
          onPress={() => {
            const tab = props.tab;
            if (tab) Sidebar.closeTab(tab.id);
          }}
        >
          <Text
            class="text-ink-caption transition-colors group-hover:text-ink group-focus-visible:text-ink"
            style={{ ...uiText, ...press.timing() }}
          >
            {"\u00d7"}
          </Text>
        </View>
      </If>
    </View>
  );
}
