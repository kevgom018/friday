// What Friday suggests when asked: milestones for a goal, and pages to consult for a task. The
// user picks what to keep, and sees the exact words before the web is searched.

import { useState } from "react";
import { due } from "../format";
import type { Goal, Material, MaterialKind, Milestone, Task } from "../protocol";
import { ask, useChange, useFriday } from "../state/friday";
import { Action, Field, IconAction, Problem, Toggle } from "../ui/parts";

export function Milestones({ goal, onDone }: { goal: Goal; onDone: () => void }) {
  const { transport } = useFriday();
  const { busy, error, run } = useChange();
  const [found, setFound] = useState<(Milestone & { keep: boolean })[]>();
  const kept = found?.filter(({ keep }) => keep) ?? [];

  if (!found) {
    const suggest = () =>
      run(async () => {
        const request = { type: "suggest_milestones", goal: goal.id } as const;
        const { milestones } = await ask(transport, request, "milestones");
        setFound(milestones.map((milestone) => ({ ...milestone, keep: true })));
      });
    return (
      <>
        <Action isDisabled={busy} onPress={suggest}>
          {busy ? "Friday is thinking…" : "Suggest milestones"}
        </Action>
        <Problem>{error}</Problem>
      </>
    );
  }
  const save = () =>
    run(async () => {
      for (const milestone of kept) {
        const { title, target_date } = milestone;
        await transport.request({ type: "save_goal", title, target_date, parent_id: goal.id });
        // If a later one fails, trying again must not add this one twice.
        setFound((all) => all?.filter((it) => it.title !== title));
      }
      onDone();
    });
  return (
    <fieldset className="advice">
      <legend>Milestones to keep</legend>
      {found.map((milestone) => (
        <Toggle
          key={milestone.title}
          isSelected={milestone.keep}
          onChange={(keep) =>
            setFound(found.map((it) => (it.title === milestone.title ? { ...it, keep } : it)))
          }
        >
          {milestone.title} <span className="mono hint">{due(milestone.target_date).label}</span>
        </Toggle>
      ))}
      <div className="advice-actions">
        <Action tone="primary" isDisabled={busy || kept.length === 0} onPress={save}>
          Add {kept.length === 1 ? "1 milestone" : `${kept.length} milestones`}
        </Action>
        <Action isDisabled={busy} onPress={() => setFound(undefined)}>
          None of them
        </Action>
      </div>
      <Problem>{error}</Problem>
    </fieldset>
  );
}

const KINDS: { kind: MaterialKind; label: string }[] = [
  { kind: "theory", label: "To understand it" },
  { kind: "practice", label: "To practice" },
];

export function StudyMaterial({ task }: { task: Task }) {
  const { transport, host } = useFriday();
  const { busy, error, run } = useChange();
  const [pages, setPages] = useState(task.material ?? []);
  const [words, setWords] = useState<Record<MaterialKind, string>>();

  const suggest = () =>
    run(async () => {
      const { theory, practice } = await ask(
        transport,
        { type: "suggest_searches", task: task.id },
        "searches",
      );
      setWords({ theory: theory ?? "", practice: practice ?? "" });
    });
  const search = (words: Record<MaterialKind, string>) =>
    run(async () => {
      const found = await ask(transport, { type: "find_material", task: task.id, ...words }, "task");
      setPages(found.task.material ?? []);
      setWords(undefined);
    });
  const drop = ({ link }: Material) =>
    run(async () => {
      const left = await ask(transport, { type: "drop_material", task: task.id, link }, "task");
      setPages(left.task.material ?? []);
    });

  return (
    <fieldset className="advice">
      <legend>Study material</legend>
      {KINDS.map(({ kind, label }) => {
        const here = pages.filter((page) => page.kind === kind);
        return (
          here.length > 0 && (
            <section key={kind} aria-label={label}>
              <h3>{label}</h3>
              <ul className="pages">
                {here.map((page) => (
                  <li key={page.link}>
                    <div>
                      <Action
                        tone="quiet"
                        isDisabled={!host}
                        onPress={() => run(async () => host?.openLink(page.link))}
                      >
                        {page.title}
                      </Action>
                      <p className="hint">
                        <span className="mono">{new URL(page.link).host}</span>
                        {page.why && ` · ${page.why}`}
                      </p>
                    </div>
                    <IconAction
                      icon="close"
                      label={`Remove ${page.title}`}
                      isDisabled={busy}
                      onPress={() => drop(page)}
                    />
                  </li>
                ))}
              </ul>
            </section>
          )
        );
      })}
      {words ? (
        <>
          <p className="hint">
            Exactly these words go to the search service. Change them, or leave one empty.
          </p>
          {KINDS.map(({ kind, label }) => (
            <Field
              key={kind}
              label={label}
              value={words[kind]}
              onChange={(text) => setWords({ ...words, [kind]: text })}
            />
          ))}
          <div className="advice-actions">
            <Action
              tone="primary"
              icon="search"
              isDisabled={busy || !(words.theory.trim() || words.practice.trim())}
              onPress={() => search(words)}
            >
              {busy ? "Searching…" : "Search the web"}
            </Action>
            <Action isDisabled={busy} onPress={() => setWords(undefined)}>
              Don’t search
            </Action>
          </div>
        </>
      ) : (
        <Action isDisabled={busy} onPress={suggest}>
          {busy ? "Friday is thinking…" : pages.length > 0 ? "Find other material" : "Find study material"}
        </Action>
      )}
      <Problem>{error}</Problem>
    </fieldset>
  );
}
