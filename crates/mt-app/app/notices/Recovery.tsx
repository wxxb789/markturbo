import { Text, untracked, View } from "nsh";
import { Notices, type RecoveryRow } from "app/native";
import { PrimaryAction, QuietAction } from "../ui/Quiet";
import { ui, uiText } from "../ui/tokens";
import { recovery } from "./bridge";

const row = { flexDirection: "row", flexWrap: "wrap", gap: ui.space3, paddingBottom: ui.space3 } as const;

export function Recovery() {
  return (
    <View class="w-full">
      <If when={recovery().rows.length > 1}>
        <View testID="recovery-actions" class="w-full" style={row}>
          <PrimaryAction
            testID="recovery-restore-all"
            label={recovery().restoreAll}
            onPress={() => Notices.restoreAll()}
          />
          <QuietAction
            testID="recovery-discard-all"
            label={recovery().discardAll}
            onPress={() => Notices.discardAll()}
          />
        </View>
      </If>
      <Each of={recovery().rows} key={(item: RecoveryRow) => item.key}>
        {(item, position) => {
          const index = untracked(position);
          return (
            <View testID={`recovery-row-${index}`} class="w-full" style={{ ...row, alignItems: "center" }}>
              <View style={{ flexGrow: 1, flexBasis: 0, minWidth: 0 }}>
                <Text class="text-ink" style={{ ...uiText, numberOfLines: 1 }}>
                  {item().label}
                </Text>
              </View>
              <If when={index === 0 && recovery().ringFirst}>
                <PrimaryAction
                  testID={`recovery-restore-${index}`}
                  label={recovery().restore}
                  disabled={!recovery().enabled}
                  onPress={() => Notices.restore(item().key)}
                />
              </If>
              <If when={index !== 0 || !recovery().ringFirst}>
                <QuietAction
                  testID={`recovery-restore-${index}`}
                  label={recovery().restore}
                  disabled={!recovery().enabled}
                  onPress={() => Notices.restore(item().key)}
                />
              </If>
              <QuietAction
                testID={`recovery-discard-${index}`}
                label={recovery().discard}
                disabled={!recovery().enabled}
                onPress={() => Notices.discard(item().key)}
              />
            </View>
          );
        }}
      </Each>
    </View>
  );
}
