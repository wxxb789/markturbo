import {
  cleanup,
  computed,
  createAnimatedValue,
  Easing,
  effect,
  reduceMotion,
  signal,
  untracked,
  View,
  type AccessibilityRole,
  type AccessibilityState,
  type JSX,
  type ViewRef,
} from "nsh";
import { Titlebar, type TitlebarCommand } from "app/native";
import { Pressable } from "../ui/Pressable";
import { Label } from "../ui/Text";
import { ui } from "../ui/tokens";
import { model, strings } from "./bridge";

const MENU_W = 240;
const easing = Easing.bezier(ui.easeOut[0]!, ui.easeOut[1]!, ui.easeOut[2]!, ui.easeOut[3]!);

export function Menu() {
  const visible = signal(false);
  const opacity = createAnimatedValue(0);
  const scale = createAnimatedValue(reduceMotion() ? 1 : ui.menuScale);
  const open = computed(() => model().menuOpen);
  let wasOpen = false;
  let wasReduced = reduceMotion();
  let hide: ReturnType<typeof setTimeout> | undefined;
  const hideAfter = (duration: number) => {
    clearTimeout(hide);
    hide = setTimeout(() => visible.set(false), duration);
  };
  cleanup(() => clearTimeout(hide));
  effect(() => {
    const isOpen = open();
    const reduced = reduceMotion();
    const openChanged = isOpen !== wasOpen;
    const motionChanged = reduced !== wasReduced;
    wasOpen = isOpen;
    wasReduced = reduced;
    if (!openChanged) {
      if (motionChanged && reduced) {
        void opacity.timing(isOpen ? 1 : 0, { duration: ui.reducedCrossfadeMs, easing });
        scale.set(1);
        if (!isOpen) hideAfter(ui.reducedCrossfadeMs);
      }
      return;
    }
    if (isOpen) {
      clearTimeout(hide);
      if (!untracked(visible) && !reduced) scale.set(ui.menuScale);
      visible.set(true);
      void opacity.timing(1, { duration: reduced ? ui.reducedCrossfadeMs : ui.menuEnterMs, easing });
      if (reduced) scale.set(1);
      else void scale.timing(1, { duration: ui.menuEnterMs, easing });
    } else {
      const duration = reduced ? ui.reducedCrossfadeMs : ui.menuExitMs;
      void opacity.timing(0, { duration, easing });
      void scale.stop();
      if (reduced) scale.set(1);
      hideAfter(duration);
    }
  });
  return (
    <If when={visible()}>
      <Panel open={open} opacity={opacity} scale={scale} />
    </If>
  );
}

type Animated = ReturnType<typeof createAnimatedValue>;

function Panel(props: { open: () => boolean; opacity: Animated; scale: Animated }) {
  const first = signal<ViewRef>();
  const rows = computed<{ document: boolean; folder: boolean; web: boolean }>((previous) => {
    const now = model();
    if (previous && !now.menuOpen) return previous;
    return { document: now.hasDocument, folder: now.hasFolder, web: now.webPreview };
  });
  effect(() => {
    if (props.open()) first()?.focus();
  });
  const context = () => rows().folder || rows().document;
  return (
    <View
      testID="title-menu"
      focusable={false}
      class="absolute flex-col bg-room border-hairline"
      style={{
        top: ui.titleRowH,
        right: 0,
        width: MENU_W,
        paddingVertical: ui.space2,
        borderWidth: ui.hairline,
        transformOrigin: "top right",
        opacity: props.opacity,
        scale: props.scale,
        pointerEvents: model().menuOpen ? "auto" : "none",
      }}
    >
      <Row
        testID="title-menu-open-folder"
        command="openFolder"
        label={strings().openFolder}
        hint={strings().openFolderKeys}
        onNode={(node) => first.set(node)}
      />
      <Row testID="title-menu-new-file" command="newFile" label={strings().newFile} hint={strings().newFileKeys} />
      <Row testID="title-menu-paste" command="paste" label={strings().paste} />
      <If when={model().sampleAvailable}>
        <Row testID="title-menu-open-sample" command="openSample" label={strings().openSample} />
      </If>
      <Divider />
      <If when={rows().document}>
        <View>
          <Row testID="title-menu-save" command="save" label={strings().save} hint={strings().saveKeys} />
          <Row testID="title-menu-save-as" command="saveAs" label={strings().saveAs} hint={strings().saveAsKeys} />
          <Row
            testID="title-menu-web"
            command="webPreview"
            label={strings().webPreview}
            role="switch"
            accessibilityState={{ checked: rows().web }}
          >
            <Label class="text-ink-caption">{rows().web ? strings().on : strings().off}</Label>
          </Row>
          <Row
            testID="title-menu-fullscreen"
            command="fullscreen"
            label={strings().fullscreen}
            hint={strings().fullscreenKeys}
          />
          <Row
            testID="title-menu-translate"
            command="translate"
            label={strings().translate}
            disabled={model().translating}
          />
          <Row
            testID="title-menu-review-selection"
            command="reviewSelection"
            label={strings().reviewSelection}
            disabled={model().reviewBusyElsewhere}
            description={model().reviewBusyElsewhere ? strings().reviewWaiting : undefined}
          />
          <If when={model().reviewBusyElsewhere}>
            <View
              testID="title-menu-review-wait"
              class="w-full"
              style={{ paddingHorizontal: ui.space3, paddingBottom: ui.space2 }}
            >
              <Label class="text-ink-caption">{strings().reviewWaiting}</Label>
            </View>
          </If>
        </View>
      </If>
      <If when={context()}>
        <Row testID="title-menu-context" command="context" label={strings().context} />
      </If>
      <If when={context()}>
        <Divider />
      </If>
      <Row testID="title-menu-settings" command="settings" label={strings().settings} />
      <Row testID="title-menu-quit" command="quit" label={strings().quit} />
    </View>
  );
}

function Divider() {
  return (
    <View testID="title-menu-divider" style={{ paddingHorizontal: ui.space3, paddingVertical: ui.space2 }}>
      <View class="w-full bg-hairline" style={{ height: ui.hairline }} />
    </View>
  );
}

function Row(props: {
  testID: string;
  command: TitlebarCommand;
  label: string;
  hint?: string;
  disabled?: boolean;
  description?: string;
  role?: AccessibilityRole;
  accessibilityState?: AccessibilityState;
  onNode?: (node: ViewRef) => void;
  children?: JSX.Element;
}) {
  return (
    <Pressable
      ref={(node: ViewRef) => props.onNode?.(node)}
      testID={props.testID}
      role={props.role ?? "button"}
      accessibilityLabel={props.label}
      accessibilityDescription={props.description}
      accessibilityState={props.accessibilityState}
      disabled={!model().menuOpen || props.disabled}
      focusable={model().menuOpen}
      class="w-full"
      style={{
        flexDirection: "row",
        alignItems: "center",
        gap: ui.space3,
        paddingHorizontal: ui.space3,
        paddingVertical: ui.space2,
      }}
      onPress={() => Titlebar.run(props.command)}
    >
      <Label
        grow
        truncate
        class={`${props.disabled ? "text-ink-rest-45" : "text-ink-rest"} group-hover:text-ink group-hover:underline group-focus-visible:text-ink group-focus-visible:underline`}
      >
        {props.label}
      </Label>
      <If when={props.hint}>
        <Label class="text-ink-caption">{props.hint}</Label>
      </If>
      {props.children}
    </Pressable>
  );
}
