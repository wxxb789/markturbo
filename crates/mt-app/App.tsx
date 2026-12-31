import { mount } from "nsh";
import { Window } from "nsh/desktop";
import { Host, Shell } from "app/native";

mount(() => (
  <Window id="main" title="MarkTurbo" defaultSize={{ width: 1280, height: 800 }}>
    <Host />
    <Shell />
  </Window>
));
