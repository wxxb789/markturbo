import { computed, List, Text, View, type Accessor } from "nsh";
import { Sidebar, type TreeRow } from "app/native";
import { ui, uiText } from "../ui/tokens";
import { model, sizes, tabs, tree } from "./bridge";
import { feedback, plate } from "./feedback";
import { FileLine, indentation, markSlot, rowName } from "./FileLine";

const gone: TreeRow = { path: "", name: "", depth: 0, isDir: false, expanded: false };

type Rows = {
  version: number;
  length: number;
  at: (index: number) => TreeRow;
  spliceFrom: (previous: unknown) => readonly [number, number, number] | undefined;
};

export function Tree() {
  const rows = computed((): Rows => {
    const next = tree();
    return {
      version: next.version,
      length: next.length,
      at: (index) => Sidebar.treeRow(index) ?? gone,
      spliceFrom: (previous) =>
        (previous as Rows).version === next.version - 1 ? [next.at, next.removed, next.inserted] : undefined,
    };
  });
  return (
    <View testID="sidebar-tree" style={{ width: "100%", flexDirection: "column" }}>
      <List each={rows()} estimatedItemSize={sizes.rowH} contentStyle={{ rowGap: ui.hairline }} viewport="parent">
        {(row) => <Row row={row} />}
      </List>
    </View>
  );
}

function Row(props: { row: Accessor<TreeRow> }) {
  const folder = computed(() => props.row().isDir);
  return (
    <If when={folder()} else={<File row={props.row} />}>
      <Folder row={props.row} />
    </If>
  );
}

function File(props: { row: Accessor<TreeRow> }) {
  const tab = computed(() => tabs().all.find((tab) => tab.path === props.row().path));
  return (
    <FileLine
      testID="sidebar-file"
      depth={props.row().depth}
      tab={tab()}
      title={props.row().name}
      onPress={() => Sidebar.openEntry(props.row().path)}
    />
  );
}

function Folder(props: { row: Accessor<TreeRow> }) {
  const press = feedback();
  return (
    <View
      testID="sidebar-folder"
      role="button"
      accessibilityLabel={props.row().name}
      accessibilityState={{ expanded: props.row().expanded }}
      disabled={!model().open}
      focusable={model().open}
      class={`group cursor-pointer border border-transparent focus-visible:border-ink ${plate}`}
      style={{
        ...press.timing(),
        borderWidth: ui.hairline,
        flexDirection: "row",
        alignItems: "center",
        width: "100%",
        height: sizes.rowH,
        paddingLeft: indentation(props.row().depth),
        gap: ui.space2,
      }}
      {...press.events}
      onPress={() => Sidebar.toggleFolder(props.row().path)}
    >
      <View style={markSlot()}>
        <Text class="text-ink-caption" style={uiText}>
          {props.row().expanded ? "\u25be" : "\u25b8"}
        </Text>
      </View>
      <Text class={`${rowName} text-ink-rest`} style={{ ...uiText, ...press.timing() }}>
        {props.row().name}
      </Text>
    </View>
  );
}
