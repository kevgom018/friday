import { useState } from "react";
import { ago } from "../format";
import type { Backups as BackupsRecord } from "../protocol";
import { useChange, useFriday, useRead } from "../state/friday";
import type { BackupSummary, Host } from "../transport";
import { Action, Field, Problem, Sheet, Toggle } from "../ui/parts";

const when = (iso: string) =>
  new Date(iso).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
const size = (bytes: number) => `${(bytes / 1_000_000).toFixed(1)} MB`;
const count = (number: number, what: string) => `${number} ${what}${number === 1 ? "" : "s"}`;

/** Encrypted copies of everything Friday knows, in a folder of the user's. Only on the computer that
 * Friday runs on: it takes the keychain. */
export function Backups({ host }: { host: Host }) {
  const { data, error } = useRead({ type: "get_backups" }, "backups");
  const backups = data?.backups;
  return (
    <section className="panel" aria-labelledby="backups">
      <h2 id="backups">Backups</h2>
      <p className="hint">
        An encrypted copy of your chats, work, schedule, notes and settings, in a folder that you choose. Keys
        and sign-ins aren’t in it: they never leave this computer’s keychain.
      </p>
      <Problem>{error?.message}</Problem>
      {backups && <Kept host={host} backups={backups} />}
    </section>
  );
}

/** A file outside the folder, such as on a disk. */
const ANOTHER = "";

function Kept({ host, backups }: { host: Host; backups: BackupsRecord }) {
  const { busy, error, send } = useChange();
  const [choosing, setChoosing] = useState(false);
  const [restoring, setRestoring] = useState<string>();
  const { nightly, has_passphrase, problem, made_at, items } = backups;
  return (
    <>
      <Toggle
        isSelected={nightly}
        // Without a passphrase there's nothing to encrypt them with.
        onChange={(on) =>
          on && !has_passphrase ? setChoosing(true) : void send({ type: "set_backups", nightly: on })
        }
      >
        Back up every night
      </Toggle>
      <p className="hint">
        {made_at ? (
          <>
            Last backup <time dateTime={made_at}>{ago(made_at)}</time>
          </>
        ) : (
          "No backup yet"
        )}
        {" · "}
        {has_passphrase ? "encrypted with your passphrase" : "no passphrase yet"}
      </p>
      <Problem>{error ?? (problem && `The last backup didn’t work: ${problem}`)}</Problem>
      <footer className="backup-actions">
        <Action isDisabled={busy} onPress={() => setChoosing(true)}>
          {has_passphrase ? "Change the passphrase" : "Choose a passphrase"}
        </Action>
        <Action
          tone="primary"
          isDisabled={busy || !has_passphrase}
          onPress={() => send({ type: "make_backup" })}
        >
          {busy ? "Working…" : "Back up now"}
        </Action>
      </footer>
      <Where key={`${backups.folder} ${backups.keep}`} backups={backups} />
      {items.length > 0 && (
        <ul className="old-events" aria-label="Backups">
          {items.map((backup) => (
            <li key={backup.name}>
              <span>
                {when(backup.made_at)} <span className="hint">{size(backup.bytes)}</span>
              </span>
              <Action
                aria-label={`Restore the backup from ${when(backup.made_at)}`}
                onPress={() => setRestoring(backup.name)}
              >
                Restore
              </Action>
            </li>
          ))}
        </ul>
      )}
      <Action tone="quiet" onPress={() => setRestoring(ANOTHER)}>
        Restore a backup from another folder
      </Action>
      {choosing && <ChoosePassphrase host={host} onClose={() => setChoosing(false)} />}
      {restoring !== undefined && (
        <Restore host={host} name={restoring} onClose={() => setRestoring(undefined)} />
      )}
    </>
  );
}

function Where({ backups }: { backups: BackupsRecord }) {
  const before = (backups.is_chosen && backups.folder) || "";
  const [folder, setFolder] = useState(before);
  const [keep, setKeep] = useState(String(backups.keep));
  const { busy, error, send } = useChange();
  const isChanged = folder.trim() !== before || Number(keep) !== backups.keep;
  return (
    <form
      onSubmit={(event) => {
        event.preventDefault();
        void send({
          type: "set_backups",
          ...(folder.trim() === before ? {} : { folder: folder.trim() }),
          ...(Number(keep) === backups.keep ? {} : { keep: Math.max(0, Math.round(Number(keep))) }),
        });
      }}
    >
      <div className="field-row">
        <Field
          label="Folder"
          mono
          value={folder}
          onChange={setFolder}
          placeholder={backups.is_chosen ? undefined : backups.folder}
          hint="Empty is the usual one: Friday, in iCloud Drive."
        />
        <Field
          label="Backups to keep"
          type="number"
          value={keep}
          onChange={setKeep}
          hint="Older ones are deleted."
        />
      </div>
      <Problem>{error}</Problem>
      {isChanged && (
        <footer>
          <Action type="submit" tone="primary" isDisabled={busy}>
            Save
          </Action>
        </footer>
      )}
    </form>
  );
}

type SheetProps = { host: Host; onClose: () => void };

function ChoosePassphrase({ host, onClose }: SheetProps) {
  const [passphrase, setPassphrase] = useState("");
  const [again, setAgain] = useState("");
  const { transport } = useFriday();
  const { busy, error, run } = useChange();
  return (
    <Sheet title="Passphrase for your backups" onClose={onClose}>
      <form
        onSubmit={async (event) => {
          event.preventDefault();
          const saved = await run(async () => {
            await host.savePassphrase(passphrase, again);
            await transport.request({ type: "set_backups", nightly: true });
          });
          if (saved) onClose();
        }}
      >
        <p>
          Nobody can bring it back, not even Friday. <strong>Keep it somewhere else too</strong>, such as in a
          password manager or on paper: if you lose this computer, its keychain goes with it.
        </p>
        <Field label="Passphrase" type="password" value={passphrase} onChange={setPassphrase} autoFocus />
        <Field
          label="The same again"
          type="password"
          value={again}
          onChange={setAgain}
          hint="At least 12 characters, such as four or five words that don’t belong together. Backups you already have keep the one they were made with."
        />
        <Problem>{error}</Problem>
        <footer>
          <Action onPress={onClose}>Cancel</Action>
          <Action tone="primary" type="submit" isDisabled={busy || !passphrase || !again}>
            {busy ? "Saving…" : "Save and back up every night"}
          </Action>
        </footer>
      </form>
    </Sheet>
  );
}

/** Opens it first, and only then asks. */
function Restore({ host, name, onClose }: SheetProps & { name: string }) {
  const [file, setFile] = useState(name);
  const [passphrase, setPassphrase] = useState("");
  const [opened, setOpened] = useState<BackupSummary>();
  const { setRestored } = useFriday();
  const { busy, error, run } = useChange();
  const close = () => {
    if (opened) void host.closeBackup();
    onClose();
  };
  if (opened) {
    return (
      <Sheet title="Restore this backup?" onClose={close}>
        <p>
          It’s from <strong>{when(opened.made_at)}</strong>, with{" "}
          {count(opened.conversations, "conversation")}, {count(opened.tasks, "task")} and{" "}
          {count(opened.events, "event")}.
        </p>
        <p>
          It takes the place of everything Friday has here now, which is moved aside and not deleted. An
          answer that Friday is writing stops.
          {!opened.has_settings && " It has no settings that this Friday can use, so the current ones stay."}
        </p>
        <Problem>{error}</Problem>
        <footer>
          <Action onPress={close} autoFocus>
            Cancel
          </Action>
          <Action
            tone="danger"
            isDisabled={busy}
            onPress={() =>
              run(async () => setRestored({ from: "backup", folder: await host.restoreBackup() }))
            }
          >
            {busy ? "Restoring…" : "Restore"}
          </Action>
        </footer>
      </Sheet>
    );
  }
  return (
    <Sheet title="Open a backup" onClose={onClose}>
      <form
        onSubmit={(event) => {
          event.preventDefault();
          void run(async () => {
            setOpened(await host.openBackup(file.trim(), passphrase));
            setPassphrase("");
          });
        }}
      >
        {name === ANOTHER && (
          <Field label="File" mono value={file} onChange={setFile} hint="Its whole path." autoFocus />
        )}
        <Field
          label="The backup’s passphrase"
          type="password"
          value={passphrase}
          onChange={setPassphrase}
          autoFocus={name !== ANOTHER}
          hint="Nothing changes yet: you’ll see what’s in it first."
        />
        <Problem>{error}</Problem>
        <footer>
          <Action onPress={onClose}>Cancel</Action>
          <Action tone="primary" type="submit" isDisabled={busy || !passphrase || !file.trim()}>
            {busy ? "Opening…" : "Open"}
          </Action>
        </footer>
      </form>
    </Sheet>
  );
}

/** Friday starts again to restore, which closes every sheet, so this one opens after that. */
export function Restored() {
  const { restored, setRestored } = useFriday();
  if (!restored) return null;
  const close = () => setRestored(undefined);
  const { from, folder, unsent } = restored;
  const isBackup = from === "backup";
  return (
    <Sheet title={isBackup ? "Restored" : "This computer has taken over"} onClose={close}>
      <p>
        Friday has what was in the {isBackup ? "backup" : "cloud copy"}. What was here before is in this
        folder:
      </p>
      <p className="mono hint">{folder}</p>
      {unsent && (
        <>
          <p>What was never sent from here is in this file, which Friday never deletes:</p>
          <p className="mono hint">{unsent}</p>
        </>
      )}
      <p>
        On another computer, save your keys again and sign in to your accounts.{" "}
        {!isBackup && "Pair your phone again, choose the Mail account, and look at where backups go. "}
        Writing the plan to Google Calendar is off until you turn it on again.
      </p>
      <footer>
        <Action tone="primary" onPress={close}>
          Done
        </Action>
      </footer>
    </Sheet>
  );
}
