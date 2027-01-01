import { computed, effect, List, Scroll, Text, untracked, View, type Accessor, type ListRef } from "nsh";
import { PaletteInput, Sidebar, type PaletteRow } from "app/native";
import { Line } from "../ui/Line";
import { ui, uiText } from "../ui/tokens";
import { palette, paletteRows, strings } from "./bridge";
import { feedback, plate } from "./feedback";

export function Palette() {
  let list: ListRef | undefined;
  const scroll = computed(() => palette().scrollCount);
  effect(() => {
    scroll();
    const row = untracked(palette).scrollRow;
    if (row == null) list?.scrollToOffset({ offset: 0, animated: false });
    else list?.scrollToIndex({ index: row, viewPosition: 0.5, animated: false });
  });
  return (
    <View testID="palette">
      <View
        testID="palette-scrim"
        focusable={false}
        class="absolute"
        style={{ top: 0, bottom: 0, left: palette().scrimLeft, width: palette().scrimWidth }}
        onPress={() => Sidebar.closePalette()}
      />
      <View
        testID="palette-line"
        class="absolute bg-room"
        style={{ top: ui.space3, left: palette().left, width: palette().width, flexDirection: "column" }}
      >
        <PaletteInput />
        <Scroll style={{ maxHeight: 360 }}>
          <View testID="palette-rows" style={{ flexDirection: "column", paddingVertical: ui.space1 }}>
            <List
              ref={(node: ListRef) => (list = node)}
              each={paletteRows().rows}
              keyExtractor={(row) => row.key}
              estimatedItemSize={ui.typeUiLine + 2 * ui.space1}
              viewport="parent"
            >
              {(row) => <Row row={row} />}
            </List>
          </View>
        </Scroll>
        <If when={palette().notice != null}>
          <View testID="palette-notice" style={{ paddingHorizontal: ui.space2, paddingBottom: ui.space2 }}>
            <Line class="text-ink-caption">{palette().notice ?? ""}</Line>
          </View>
        </If>
        <If when={palette().truncated}>
          <View testID="palette-truncated" style={{ paddingHorizontal: ui.space2, paddingBottom: ui.space2 }}>
            <Line class="text-ink-caption">{strings().truncated}</Line>
          </View>
        </If>
      </View>
    </View>
  );
}

function Row(props: { row: Accessor<PaletteRow> }) {
  const highlighted = computed(() => palette().highlighted === props.row().key);
  const press = feedback(highlighted);
  return (
    <View
      testID="palette-row"
      class={`group cursor-pointer ${plate}`}
      style={{
        ...press.timing(),
        width: "100%",
        flexDirection: "row",
        alignItems: "center",
        gap: ui.space3,
        paddingHorizontal: ui.space2,
        paddingVertical: ui.space1,
      }}
      {...press.events}
      onPress={() => Sidebar.openRow(props.row().key)}
    >
      <Text
        class={`transition-colors truncate group-hover:text-ink group-focus-visible:text-ink ${highlighted() ? "text-ink" : "text-ink-rest"}`}
        style={{ ...uiText, ...press.timing() }}
      >
        {props.row().label}
      </Text>
      <Text
        class="text-ink-caption transition-colors truncate group-hover:text-ink-rest"
        style={{ ...uiText, ...press.timing() }}
      >
        {props.row().detail}
      </Text>
    </View>
  );
}
