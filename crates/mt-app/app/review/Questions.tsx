import { View, type ViewRef } from "nsh";
import { Input } from "nsh/base";
import { Review, ReviewHeatLine, ReviewPriority, ReviewVoice } from "app/native";
import { Line } from "../ui/Line";
import { Pressable } from "../ui/Pressable";
import { QuietAction } from "../ui/Quiet";
import { ui, uiText } from "../ui/tokens";
import { model, strings } from "./bridge";
import { claimFocus } from "./claimFocus";
import { Primary } from "./Primary";

export function Questions() {
  const current = () => {
    const question = model().current;
    return question ? [question] : [];
  };
  return (
    <View testID="review-questions" class="w-full" style={{ gap: ui.space3 }}>
      <Each of={current()} key={(question) => question.index}>
        {(question) => <Current question={question()} />}
      </Each>
      <If when={model().others.length > 0}>
        <View style={{ gap: ui.space2 }}>
          <Each of={model().others} key={(row) => row.index}>
            {(row) => <Cooled row={row()} />}
          </Each>
        </View>
      </If>
    </View>
  );
}

type Question = NonNullable<ReturnType<typeof model>["current"]>;

function Current(props: { question: Question }) {
  return (
    <View testID="review-question" class="w-full" style={{ gap: ui.space2 }}>
      <ReviewPriority content={props.question.priority} emitter={props.question.emitter} stale={model().stale} />
      <ReviewVoice content={props.question.question} emitter={props.question.emitter} stale={model().stale} />
      <If when={props.question.impact != null}>
        <View>
          <Line class="text-ink-rest">{strings().whyItMatters}</Line>
          <ReviewHeatLine
            content={props.question.impact ?? ""}
            emitter={props.question.emitter}
            stale={model().stale}
            oneLine={false}
          />
        </View>
      </If>
      <If when={props.question.answerable}>
        <Answer question={props.question} />
        <View
          style={{ flexDirection: "row", flexWrap: "wrap", alignItems: "center", gap: ui.space4, paddingTop: ui.space2 }}
        >
          <Primary
            testID="review-answer-submit"
            label={strings().answer}
            onPress={() => Review.answer(props.question.index)}
          />
          <QuietAction testID="review-skip" label={strings().skip} onPress={() => Review.skip(props.question.index)} />
        </View>
      </If>
    </View>
  );
}

function Answer(props: { question: Question }) {
  const claim = claimFocus(() => `answer:${props.question.index}`);
  return (
    <View
      testID="review-answer"
      class="w-full border-transparent focus-within:border-ink"
      style={{ padding: 2, borderWidth: ui.hairline }}
    >
      <Input
        ref={(node: ViewRef) => claim(node)}
        testID="review-answer-input"
        accessibilityLabel={props.question.question}
        value={props.question.answer}
        autoCorrect={false}
        placeholder={strings().typeYourAnswer}
        onChange={({ value }) => Review.setAnswer(props.question.index, value)}
        onSubmit={() => Review.answer(props.question.index)}
        class="bg-room border-ink-16 focus-visible:border-ink"
        style={{ ...uiText, height: 40, paddingHorizontal: ui.space3, borderWidth: ui.hairline }}
      />
    </View>
  );
}

type Row = ReturnType<typeof model>["others"][number];

function Cooled(props: { row: Row }) {
  return (
    <If
      when={!model().stale}
      else={
        <View testID="review-question-line" class="w-full">
          <CooledWords row={props.row} />
        </View>
      }
    >
      <Pressable
        testID="review-question-line"
        accessibilityLabel={props.row.question}
        class="w-full"
        onPress={() => Review.reopen(props.row.index)}
      >
        <CooledWords row={props.row} />
      </Pressable>
    </If>
  );
}

function CooledWords(props: { row: Row }) {
  return (
    <View style={{ flexDirection: "row", alignItems: "center", gap: ui.space3 }}>
      <ReviewHeatLine content={props.row.priority} emitter={props.row.emitter} stale={model().stale} oneLine={false} />
      <View style={{ flex: 1, minWidth: 0 }}>
        <ReviewHeatLine content={props.row.question} emitter={props.row.emitter} stale={model().stale} oneLine />
      </View>
      <If when={props.row.answered}>
        <Line class="text-ink-rest">{strings().answered}</Line>
      </If>
      <If when={props.row.skipped}>
        <Line class="text-ink-caption">{strings().skipped}</Line>
      </If>
    </View>
  );
}
