import { useState } from "react";
import type {
  KeyInfo,
  KeyUse,
  PlannerChanges,
  PlannerSettings,
  Settings as SettingsRecord,
} from "../protocol";
import { APPEARANCES, type Appearance } from "../state/appearance";
import { useChange, useFriday, useRead } from "../state/friday";
import { Action, Badge, Choice, Field, Problem, ScreenHeader, Toggle } from "../ui/parts";
import { Backups } from "./Backups";
import { Cloud } from "./Cloud";
import { Connections } from "./Connections";
import { Devices } from "./Devices";
import { Notifications } from "./Notifications";

type Props = { appearance: Appearance; onAppearance: (appearance: Appearance) => void };

export function Settings({ appearance, onAppearance }: Props) {
  const { host } = useFriday();
  const { data, error } = useRead({ type: "get_settings" }, "settings");
  const settings = data?.settings;
  return (
    <section className="screen" aria-label="Settings">
      <ScreenHeader title="Settings" />
      <div className="screen-body narrow">
        <Problem>{error?.message}</Problem>
        {/* A phone can't change them: Friday refuses it (docs/decisions/0042). */}
        {settings && !host && (
          <>
            <Elsewhere settings={settings} />
            <Notifications />
            <Connections />
          </>
        )}
        {settings && host && (
          <>
            <Location settings={settings} />
            {/* A new key makes a new form when the file changes elsewhere. */}
            <Assistant key={JSON.stringify(settings)} settings={settings} />
            <Planning key={JSON.stringify(settings.planner)} planner={settings.planner} />
            <Connections />
            <Keys keys={settings.keys} />
            <Devices />
            <Backups host={host} />
            <Cloud host={host} />
          </>
        )}
        <section className="panel" aria-labelledby="appearance">
          <h2 id="appearance">Appearance</h2>
          <Choice
            hideLabel
            label="Appearance"
            value={appearance}
            onChange={onAppearance}
            options={APPEARANCES.map((id) => ({ id, label: id.charAt(0).toUpperCase() + id.slice(1) }))}
          />
        </section>
      </div>
    </section>
  );
}

/** The settings to look at, and the audit log, which has no place of its own on a phone. */
function Elsewhere({ settings }: { settings: SettingsRecord }) {
  const model = settings.providers.find(({ name }) => name === settings.default_provider)?.model;
  return (
    <section className="panel" aria-labelledby="friday">
      <h2 id="friday">Friday</h2>
      <dl className="tool-input">
        <div>
          <dt>Model</dt>
          <dd className="mono">{model}</dd>
        </div>
        <div>
          <dt>Study hours</dt>
          <dd className="mono">{settings.planner.study_hours}</dd>
        </div>
      </dl>
      <p className="hint">
        Settings, keys, accounts, devices, backups and the cloud copy are changed on your Mac.
      </p>
      <a href="#/audit">What Friday did</a>
    </section>
  );
}

function Location({ settings }: { settings: SettingsRecord }) {
  const { busy, error, send } = useChange();
  return (
    <div className="location">
      <p className="mono hint">{settings.location}</p>
      {!settings.exists && (
        <>
          <p>This file doesn’t exist yet, so Friday uses its built-in settings.</p>
          <Action isDisabled={busy} onPress={() => send({ type: "init_config" })}>
            Create friday.toml
          </Action>
        </>
      )}
      <Problem>{error}</Problem>
    </div>
  );
}

function Assistant({ settings }: { settings: SettingsRecord }) {
  const infoOf = (name: string) => settings.providers.find((provider) => provider.name === name);
  const modelOf = (name: string) => infoOf(name)?.model ?? "";
  const thenOf = (name: string) => infoOf(name)?.fallback_models?.join(", ") ?? "";
  const [provider, setProvider] = useState(settings.default_provider);
  const [model, setModel] = useState(modelOf(settings.default_provider));
  const [then, setThen] = useState(thenOf(settings.default_provider));
  const [privately, setPrivately] = useState(settings.private_provider ?? "");
  const [offline, setOffline] = useState(settings.offline_provider ?? "");
  const [name, setName] = useState(settings.assistant_name);
  const [user, setUser] = useState(settings.user_name ?? "");
  const [persona, setPersona] = useState(settings.persona ?? "");
  const { busy, error, send } = useChange();
  const ifChanged = (value: string, before: string | null) => (value === (before ?? "") ? undefined : value);
  const changes = {
    default_provider: ifChanged(provider, settings.default_provider),
    private_provider: ifChanged(privately, settings.private_provider ?? null),
    offline_provider: ifChanged(offline, settings.offline_provider ?? null),
    models: model === modelOf(provider) ? {} : { [provider]: model },
    fallback_models:
      then === thenOf(provider) ? undefined : { [provider]: then.split(",").map((it) => it.trim()) },
    assistant_name: ifChanged(name, settings.assistant_name),
    user_name: ifChanged(user, settings.user_name),
    persona: ifChanged(persona, settings.persona),
  };
  const isChanged = Object.values(changes).some((change) =>
    typeof change === "object" ? Object.keys(change).length > 0 : change !== undefined,
  );
  return (
    <section className="panel" aria-labelledby="assistant">
      <h2 id="assistant">Assistant</h2>
      <form
        onSubmit={(event) => {
          event.preventDefault();
          void send({ type: "update_settings", ...changes });
        }}
      >
        <div className="field-row">
          <Choice
            label="Provider"
            value={provider}
            options={settings.providers.map(({ name }) => ({ id: name, label: name }))}
            onChange={(provider) => {
              setProvider(provider);
              setModel(modelOf(provider));
              setThen(thenOf(provider));
            }}
          />
          <Field label="Model" mono value={model} onChange={setModel} />
        </div>
        {infoOf(provider)?.fallback_models && (
          <Field
            label="After its daily limit"
            mono
            value={then}
            onChange={setThen}
            hint="Models of the same provider that take over for the rest of the day, in this order, with commas between them. Empty stops at the limit."
          />
        )}
        <Choice
          label="For private content"
          value={privately}
          options={[
            { id: "", label: "The same provider" },
            ...settings.providers.map(({ name }) => ({ id: name, label: name })),
          ]}
          onChange={setPrivately}
        />
        <p className="hint">
          Used once a conversation has email, grades, calendars or another service’s content in it. One that
          runs on this computer keeps them here.
        </p>
        <Choice
          label="When the internet is down"
          value={offline}
          options={[
            { id: "", label: "Wait for it" },
            ...settings.providers
              .filter(({ is_here }) => is_here)
              .map(({ name, model }) => ({ id: name, label: `${name} (${model})` })),
          ]}
          onChange={setOffline}
        />
        <p className="hint">
          A model on this computer, such as Ollama’s, that answers while the usual one can’t be reached. Also
          in private conversations, since nothing leaves the computer.
        </p>
        <div className="field-row">
          <Field label="Assistant’s name" value={name} onChange={setName} />
          <Field label="What it calls you" value={user} onChange={setUser} />
        </div>
        <Field
          label="Persona"
          long
          value={persona}
          onChange={setPersona}
          hint="How Friday should behave, in your words. Empty uses the built-in one."
        />
        <Problem>{error}</Problem>
        <footer>
          <Action tone="primary" type="submit" isDisabled={busy || !isChanged}>
            Save
          </Action>
        </footer>
      </form>
    </section>
  );
}

const DAYS = [
  { id: "mon", label: "Monday" },
  { id: "tue", label: "Tuesday" },
  { id: "wed", label: "Wednesday" },
  { id: "thu", label: "Thursday" },
  { id: "fri", label: "Friday" },
  { id: "sat", label: "Saturday" },
  { id: "sun", label: "Sunday" },
] as const;

type Numbers =
  "longest_block_minutes" | "shortest_block_minutes" | "break_minutes" | "daily_minutes" | "buffer_hours";

const NUMBERS: { id: Numbers; label: string }[] = [
  { id: "longest_block_minutes", label: "Longest block (minutes)" },
  { id: "shortest_block_minutes", label: "Shortest block (minutes)" },
  { id: "break_minutes", label: "Break between blocks (minutes)" },
  { id: "daily_minutes", label: "Most work in a day (minutes)" },
  { id: "buffer_hours", label: "Done before a deadline (hours)" },
];

function Planning({ planner }: { planner: PlannerSettings }) {
  const [form, setForm] = useState(planner);
  const { busy, error, send } = useChange();
  const set = (changes: Partial<PlannerSettings>) => setForm({ ...form, ...changes });
  const days: Record<string, string> = {};
  for (const { id } of DAYS) {
    const hours = form.days[id]?.trim() ?? "";
    if (hours !== (planner.days[id] ?? "")) days[id] = hours;
  }
  const numbers = NUMBERS.filter(({ id }) => form[id] !== planner[id]).map(({ id }) => [id, form[id]]);
  const changes: PlannerChanges = {
    ...(form.study_hours === planner.study_hours ? {} : { study_hours: form.study_hours }),
    ...(Object.keys(days).length > 0 ? { days } : {}),
    ...Object.fromEntries(numbers),
    ...(form.suggest === planner.suggest ? {} : { suggest: form.suggest }),
  };
  return (
    <section className="panel" aria-labelledby="planning">
      <h2 id="planning">Planning</h2>
      <p className="hint">
        When and how you like to work. Friday plans around your events, routines and sleep, and asks before
        anything goes in your schedule.
      </p>
      <form
        onSubmit={(event) => {
          event.preventDefault();
          void send({ type: "update_settings", models: {}, planner: changes });
        }}
      >
        <Field
          label="Study hours"
          mono
          value={form.study_hours}
          onChange={(study_hours) => set({ study_hours })}
          hint="Such as 09:00-21:00. Days below can be different, or “off”."
        />
        <div className="field-grid">
          {DAYS.map(({ id, label }) => (
            <Field
              key={id}
              label={label}
              mono
              placeholder="the same"
              value={form.days[id] ?? ""}
              onChange={(hours) => set({ days: { ...form.days, [id]: hours } })}
            />
          ))}
        </div>
        <div className="field-grid">
          {NUMBERS.map(({ id, label }) => (
            <Field
              key={id}
              label={label}
              type="number"
              value={String(form[id])}
              onChange={(text) => set({ [id]: Math.max(0, Math.round(Number(text))) })}
            />
          ))}
        </div>
        <Toggle isSelected={form.suggest} onChange={(suggest) => set({ suggest })}>
          Suggest how to prepare for new exams and assignments
        </Toggle>
        <Problem>{error}</Problem>
        <footer>
          <Action tone="primary" type="submit" isDisabled={busy || Object.keys(changes).length === 0}>
            Save
          </Action>
        </footer>
      </form>
    </section>
  );
}

const USES: Record<KeyUse, string> = { model: "model", search: "web search" };

function Keys({ keys }: { keys: KeyInfo[] }) {
  return (
    <section className="panel" aria-labelledby="keys">
      <h2 id="keys">Keys</h2>
      <p className="hint">
        A key goes straight to this computer’s keychain. It’s never written to a file, and can’t be read back
        here.
      </p>
      <ul className="keys">
        {keys.map((key) => (
          <KeyRow key={key.name} name={key.name} use={key.used_for} />
        ))}
      </ul>
    </section>
  );
}

const SOURCES = { keychain: "in the keychain", environment: "from the environment", none: "no key" } as const;

function KeyRow({ name, use }: { name: string; use: KeyUse }) {
  const { host } = useFriday();
  const status = useRead({ type: "status" }, "status").data;
  const [key, setKey] = useState("");
  const [result, setResult] = useState<string>();
  const { busy, error, run } = useChange();
  if (!host) return null;
  const source = use === "search" ? status?.search_key : status?.provider === name ? status.key : undefined;
  return (
    <li>
      <form
        onSubmit={async (event) => {
          event.preventDefault();
          setResult(undefined);
          const saved = await run(() => host.saveKey(name, key));
          setKey("");
          if (saved) setResult("Saved in the keychain.");
        }}
      >
        <Field label={`Key for ${name}`} type="password" mono value={key} onChange={setKey} />
        <Action type="submit" isDisabled={busy || !key.trim()}>
          Save
        </Action>
        <Action
          tone="danger"
          isDisabled={busy}
          aria-label={`Remove the key for ${name}`}
          onPress={() =>
            run(async () => {
              setResult(undefined);
              setResult((await host.removeKey(name)) ? "Removed." : "No key was saved.");
            })
          }
        >
          Remove
        </Action>
      </form>
      <span className="hint">{USES[use]}</span>
      {source && <Badge tone={source === "none" ? "idle" : "ok"}>{SOURCES[source]}</Badge>}
      {result && (
        <p role="status" className="hint">
          {result}
        </p>
      )}
      <Problem>{error}</Problem>
    </li>
  );
}
