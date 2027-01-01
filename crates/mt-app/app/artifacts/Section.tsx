import { computed, List, signal, Text, View, type Accessor } from "nsh";
import { Artifacts, type ArtifactLine } from "app/native";
import { sizes } from "../rail/bridge";
import { feedback, plate } from "../rail/feedback";
import { Line } from "../ui/Line";
import { ui, uiText } from "../ui/tokens";
import { model } from "./bridge";

export function ArtifactsSection() {
  return (
    <If when={model().heading != null}>
      <Section />
    </If>
  );
}

function Section() {
  const expanded = signal<ReadonlySet<string>>(new Set());
  const toggle = (dir: string) =>
    expanded.update((before) => {
      const next = new Set(before);
      if (!next.delete(dir)) next.add(dir);
      return next;
    });
  const lines = computed(() => {
    const open = expanded();
    return model().lines.filter((line) => line.kind !== "file" || open.has(line.dir));
  });
  return (
    <View testID="sidebar-artifacts" style={{ width: "100%", flexDirection: "column", gap: ui.space1 }}>
      <View style={{ paddingHorizontal: ui.space2, paddingBottom: ui.space1 }}>
        <Line class="text-ink-caption">{model().heading ?? ""}</Line>
      </View>
      <List
        each={lines()}
        keyExtractor={(line) => line.key}
        estimatedItemSize={sizes.rowH + ui.typeUiLine}
        contentStyle={{ rowGap: ui.hairline }}
        viewport="parent"
      >
        {(line) => {
          const header = computed(() => line().kind === "header");
          return (
            <If
              when={header()}
              else={<Entry line={line} open={expanded().has(line().dir)} toggle={() => toggle(line().dir)} />}
            >
              <View testID="artifact-origin" style={{ width: "100%", paddingHorizontal: ui.space2, paddingTop: ui.space2 }}>
                <Line class="text-ink-caption">{line().label}</Line>
              </View>
            </If>
          );
        }}
      </List>
    </View>
  );
}

function Entry(props: { line: Accessor<ArtifactLine>; open: boolean; toggle: () => void }) {
  const press = feedback();
  const control = feedback();
  const skill = computed(() => props.line().kind === "skill");
  const indent = () => {
    if (props.line().kind === "skill") return sizes.space5;
    return props.line().kind === "file" ? ui.space3 : ui.space2;
  };
  return (
    <View style={{ width: "100%", flexDirection: "row", alignItems: "center" }}>
      <If when={skill()}>
        <View
          testID="artifact-skill-toggle"
          role="button"
          accessibilityLabel={props.open ? props.line().collapse : props.line().expand}
          accessibilityState={{ expanded: props.open }}
          class={`cursor-pointer ${plate}`}
          style={{
            ...control.timing(),
            width: ui.space3,
            height: ui.space3,
            flexShrink: 0,
            alignItems: "center",
            justifyContent: "center",
          }}
          {...control.events}
          onPress={props.toggle}
        >
          <Line class="text-ink-caption">{props.open ? "\u25be" : "\u25b8"}</Line>
        </View>
      </If>
      <View
        testID="artifact-row"
        role="button"
        accessibilityLabel={props.line().name}
        class={`group cursor-pointer ${plate}`}
        style={{
          ...press.timing(),
          flex: 1,
          minWidth: 0,
          flexDirection: "column",
          paddingLeft: indent(),
          paddingRight: ui.space2,
          paddingVertical: ui.space1,
        }}
        {...press.events}
        onPress={() => Artifacts.open(props.line().path)}
      >
        <Text
          class="text-ink-rest transition-colors truncate group-hover:text-ink group-focus-visible:text-ink"
          style={{ ...uiText, ...press.timing() }}
        >
          {props.line().label}
        </Text>
        <Text
          class="text-ink-caption truncate"
          style={{ fontFamily: ui.fontUi, fontSize: sizes.caption, lineHeight: ui.typeUiLine }}
        >
          {props.line().caption}
        </Text>
      </View>
    </View>
  );
}
