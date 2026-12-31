import { mount } from "nsh";
import { Window } from "nsh/desktop";
import {
  Host,
  OverlayLayer,
  Rail,
  Room,
  SettingsLayer,
  ShellFrame,
  Stage,
  TitleBar,
  Workspace,
} from "app/native";
import { TitleRow } from "./app/titlebar/TitleRow";

mount(() => (
  <Window
    id="main"
    title="MarkTurbo"
    defaultSize={{ width: 1280, height: 800 }}
    minSize={{ width: 720, height: 480 }}
    titleBar={{ style: "hidden", height: 32 }}
    closeOnPress={false}
  >
    <Host />
    <ShellFrame>
      <TitleBar>
        <TitleRow />
      </TitleBar>
      <Room>
        <Workspace>
          <Rail />
          <Stage />
        </Workspace>
        <SettingsLayer />
      </Room>
      <OverlayLayer />
    </ShellFrame>
  </Window>
));
