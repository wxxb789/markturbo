import { mount } from "nsh";
import { Window } from "nsh/desktop";
import { Host, Shell } from "app/native";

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
    <Shell />
  </Window>
));
