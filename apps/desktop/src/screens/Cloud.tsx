import { type ReactNode, useState } from "react";
import { ago } from "../format";
import type {
  CloudCompared,
  CloudCount,
  CloudFound,
  Cloud as CloudRecord,
  CloudRoom,
  CloudUnsent,
  CloudWhy,
} from "../protocol";
import { useChange, useFriday, useRead } from "../state/friday";
import type { Host } from "../transport";
import { Action, Field, Problem, Sheet, Toggle } from "../ui/parts";

const count = (number: number, what: string) => `${number} ${what}${number === 1 ? "" : "s"}`;
const megabytes = (bytes: number) => Math.floor(bytes / 1_000_000);

/** What the connection is saved as. */
const CONNECTION = "supabase";

/** The encrypted copy in Supabase. Only on the computer that Friday runs on: it takes the keychain. */
export function Cloud({ host }: { host: Host }) {
  const { data, error } = useRead({ type: "get_cloud" }, "cloud");
  const cloud = data?.cloud;
  return (
    <section className="panel" aria-labelledby="cloud">
      <h2 id="cloud">Cloud copy</h2>
      <p className="hint">
        An encrypted copy in your own Supabase project, as soon as something changes. Friday works the same
        without internet: changes wait, and go out later. Nobody can read it there, not even you, and without
        your passphrase it’s lost.
      </p>
      <Problem>{error?.message}</Problem>
      {cloud && <Kept host={host} cloud={cloud} />}
    </section>
  );
}

const WHY: Record<CloudWhy, string> = {
  found:
    "There’s a copy already that this computer didn’t write. Take over to go on with it here, or compare both and write this computer’s in its place.",
  restored:
    "You restored a backup, and the copy may be newer. Take over to go back to what the copy has, or compare both and keep what you restored.",
  set_back:
    "The copy there is older than what this computer sent, as if somebody had set it back. You can write a new one.",
  claimed: "What was still to be sent from here is kept.",
  cloned:
    "This is a clone of another computer’s folder, and only one of them may write. What was still to be sent from here is kept.",
};

const WARNINGS: Partial<Record<CloudRoom, string>> = {
  filling: "It’s more than half full. There’s still time to think about it.",
  nearly_full: "It’s nearly full. Delete chats that you don’t need, or get a bigger plan.",
  full: "It’s full, so only deletions are sent until there’s room again.",
};

function Progress({ cloud }: { cloud: CloudRecord }): ReactNode {
  const { state, waiting, arrived_at } = cloud;
  if (state === "off") return "Off";
  if (state === "asks") return "Nothing is sent until you decide";
  if (state === "taken") return "Another computer has taken over, so Friday only reads here";
  if (!arrived_at) return `The first copy is on its way, with ${count(waiting, "change")} to go`;
  return (
    <>
      {waiting > 0 ? `${count(waiting, "change")} still to send` : "Up to date"} · everything had arrived{" "}
      <time dateTime={arrived_at}>{ago(arrived_at)}</time>
    </>
  );
}

function Kept({ host, cloud }: { host: Host; cloud: CloudRecord }) {
  const { busy, error, send } = useChange();
  const [open, setOpen] = useState<"set up" | "check" | "replace" | "delete" | "take over" | "unsent">();
  const close = () => setOpen(undefined);
  const { state, waiting, has_connection, has_passphrase, problem, bytes } = cloud;
  const warning = WARNINGS[cloud.room];
  return (
    <>
      <Toggle
        isSelected={state !== "off"}
        isDisabled={busy || !has_passphrase || state === "taken"}
        onChange={(on) => {
          if (!on) void send({ type: "turn_off_cloud", delete: false });
          else if (has_connection) void send({ type: "turn_on_cloud" });
          else setOpen("set up");
        }}
      >
        Keep a copy in the cloud
      </Toggle>
      <p className="hint">
        <Progress cloud={cloud} />
        {bytes !== undefined && ` · ${megabytes(bytes)} of ${megabytes(cloud.space)} MB`}
      </p>
      {!has_passphrase && (
        <p>Choose a passphrase under Backups first: the copy is encrypted with the same one.</p>
      )}
      {cloud.why && <p>{WHY[cloud.why]}</p>}
      {warning && <p>{warning}</p>}
      {problem && <p>It has to wait: {problem}. Nothing is lost: Friday works as always, and tries again.</p>}
      {cloud.set_aside && (
        <p className="hint">
          What was never sent from here is in <span className="mono">{cloud.set_aside}</span>
        </p>
      )}
      <Problem>{error}</Problem>
      <footer className="backup-actions">
        <Action isDisabled={busy} onPress={() => setOpen("set up")}>
          {has_connection ? "Change the connection" : "Set up"}
        </Action>
        {state === "taken" && waiting > 0 && (
          <Action isDisabled={busy} onPress={() => setOpen("unsent")}>
            What wasn’t sent
          </Action>
        )}
        {state !== "on" && (
          <Action isDisabled={busy} onPress={() => setOpen("take over")}>
            {state === "off" ? "Take over from another computer" : "Take over"}
          </Action>
        )}
        {state === "on" && cloud.is_whole && (
          <Action isDisabled={busy} onPress={() => setOpen("check")}>
            Check the copy
          </Action>
        )}
        {has_connection && has_passphrase && (state === "on" || state === "asks") && (
          <Action isDisabled={busy} onPress={() => setOpen("replace")}>
            {state === "asks" ? "Compare both" : "Write a new copy"}
          </Action>
        )}
        {state === "on" && (
          <Action tone="danger" isDisabled={busy} onPress={() => setOpen("delete")}>
            Delete the copy
          </Action>
        )}
      </footer>
      {open === "set up" && <SetUp host={host} isOn={state !== "off"} onClose={close} />}
      {open === "check" && <Check bytes={bytes} onClose={close} />}
      {open === "replace" && <Replace onClose={close} />}
      {open === "take over" && <TakeOver host={host} cloud={cloud} onClose={close} />}
      {open === "unsent" && <NotSent onClose={close} />}
      {open === "delete" && <Delete onClose={close} />}
    </>
  );
}

/** First the script, with a password that the user makes up. Then the connection that has it. */
function SetUp({ host, isOn, onClose }: { host: Host; isOn: boolean; onClose: () => void }) {
  const [password, setPassword] = useState("");
  const [again, setAgain] = useState("");
  const [script, setScript] = useState<string>();
  const [copied, setCopied] = useState(false);
  const [connection, setConnection] = useState("");
  const { transport } = useFriday();
  const { busy, error, run } = useChange();
  return (
    <Sheet title="Set up the cloud copy" onClose={onClose}>
      <form
        onSubmit={(event) => {
          event.preventDefault();
          void run(async () => setScript(await host.cloudScript(password, again)));
        }}
      >
        <p>
          In Supabase, create a project that’s only for this. This script makes a role in it that can reach
          the copy and nothing else. Make up a password for the role:
        </p>
        <div className="field-row">
          <Field
            label="Password for the role"
            type="password"
            value={password}
            onChange={setPassword}
            autoFocus
          />
          <Field label="The password again" type="password" value={again} onChange={setAgain} />
        </div>
        <p className="hint">
          At least 16 letters and digits. Your password manager can make one. The script only has what tells
          whether it’s right.
        </p>
        <Action type="submit" isDisabled={busy || !password || !again}>
          Make the script
        </Action>
      </form>
      {script && (
        <>
          <Field label="Script" long mono value={script} onChange={() => {}} />
          <Action
            onPress={() =>
              run(async () => {
                await navigator.clipboard.writeText(script);
                setCopied(true);
              })
            }
          >
            {copied ? "Copied" : "Copy the script"}
          </Action>
          <p>Paste all of it into the project’s SQL Editor, and press Run.</p>
        </>
      )}
      <form
        onSubmit={async (event) => {
          event.preventDefault();
          const saved = await run(async () => {
            await host.saveKey(CONNECTION, connection);
            if (!isOn) await transport.request({ type: "turn_on_cloud" });
          });
          setConnection("");
          if (saved) onClose();
        }}
      >
        <Field
          label="Connection"
          type="password"
          mono
          value={connection}
          onChange={setConnection}
          hint="From Connect → Session pooler, with friday_copy in the place of postgres before the dot, and the role’s password. It goes straight to this computer’s keychain."
        />
        <Problem>{error}</Problem>
        <footer>
          <Action onPress={onClose}>Cancel</Action>
          <Action tone="primary" type="submit" isDisabled={busy || !connection.trim()}>
            {busy ? "Working…" : isOn ? "Save" : "Save and turn on"}
          </Action>
        </footer>
      </form>
    </Sheet>
  );
}

const inWords = (counts: CloudCount[]) =>
  counts.map(({ count, what }) => `${count} ${what}`).join(", ") || "nothing";

function Both({ found }: { found: CloudFound }) {
  const { there, here } = found;
  return (
    <dl className="tool-input">
      <div>
        <dt>In the cloud</dt>
        <dd>
          {there
            ? (there.counts ? inWords(there.counts) : "this computer’s passphrase doesn’t open it") +
              (there.changed_at ? `, last changed ${ago(there.changed_at)}` : "")
            : "no copy yet"}
        </dd>
      </div>
      <div>
        <dt>Here</dt>
        <dd>{inWords(here)}</dd>
      </div>
    </dl>
  );
}

const compared = (item: CloudCompared) =>
  (
    [
      [item.same, "the same"],
      [item.different, "different"],
      [item.only_here, "only here"],
      [item.only_there, "only in the cloud"],
      [item.waiting, "still to be sent"],
    ] as const
  )
    .filter(([count]) => count > 0)
    .map(([count, how]) => `${count} ${how}`)
    .join(", ");

const matches = (item: CloudCompared) => item.different + item.only_here + item.only_there === 0;

/** Downloads everything, so it isn't done without being asked for. */
function Check({ bytes, onClose }: { bytes?: number; onClose: () => void }) {
  const { transport } = useFriday();
  const [items, setItems] = useState<CloudCompared[]>();
  const { busy, error, run } = useChange();
  return (
    <Sheet title="Check the cloud copy" onClose={onClose}>
      {items ? (
        <>
          <dl className="tool-input">
            {items.map((item) => (
              <div key={item.what}>
                <dt>{item.what}</dt>
                <dd>{compared(item)}</dd>
              </div>
            ))}
          </dl>
          <p role="status">
            {items.every(matches)
              ? "The copy is whole, and it has exactly what’s here."
              : "The copy doesn’t have exactly what’s here. You can write a new one."}
          </p>
        </>
      ) : (
        <p>
          Friday downloads the copy{bytes !== undefined && `, ${megabytes(bytes)} MB at most`}, opens every
          record, and compares it with what’s here. Nothing changes.
        </p>
      )}
      <Problem>{error}</Problem>
      <footer>
        <Action onPress={onClose}>{items ? "Close" : "Cancel"}</Action>
        {!items && (
          <Action
            tone="primary"
            isDisabled={busy}
            onPress={() =>
              run(async () => {
                const reply = await transport.request({ type: "check_cloud" });
                if (reply.type === "cloud_checked") setItems(reply.items);
              })
            }
          >
            {busy ? "Checking…" : "Download and check"}
          </Action>
        )}
      </footer>
    </Sheet>
  );
}

/** Shows both sides first. */
function Replace({ onClose }: { onClose: () => void }) {
  const { transport } = useFriday();
  const [found, setFound] = useState<CloudFound>();
  const [deleteFirst, setDeleteFirst] = useState(false);
  const { busy, error, run, send } = useChange();
  if (!found) {
    return (
      <Sheet title="Write a new copy" onClose={onClose}>
        <p>
          First look at what’s there and what’s here. Nothing changes yet. It takes a moment, as the
          passphrase has to open the copy.
        </p>
        <Problem>{error}</Problem>
        <footer>
          <Action onPress={onClose}>Cancel</Action>
          <Action
            tone="primary"
            isDisabled={busy}
            onPress={() =>
              run(async () => {
                const reply = await transport.request({ type: "find_cloud" });
                if (reply.type === "cloud_found") setFound(reply.found);
              })
            }
          >
            {busy ? "Looking…" : "Look at both"}
          </Action>
        </footer>
      </Sheet>
    );
  }
  return (
    <Sheet title="Replace the cloud copy?" onClose={onClose}>
      <Both found={found} />
      <p>
        A new copy of what’s here takes its place, with a new key. The old one is deleted{" "}
        {deleteFirst
          ? "first: until the new one is whole, you only have your backups."
          : "once the new one is whole."}
      </p>
      <Toggle isSelected={deleteFirst} onChange={setDeleteFirst}>
        Delete the old one first, as there’s no room for both
      </Toggle>
      <Problem>{error}</Problem>
      <footer>
        <Action onPress={onClose} autoFocus>
          Cancel
        </Action>
        <Action
          tone="danger"
          isDisabled={busy}
          onPress={async () => {
            if (await send({ type: "replace_cloud", seen: found.seen, delete_first: deleteFirst })) onClose();
          }}
        >
          {busy ? "Working…" : "Write the new copy"}
        </Action>
      </footer>
    </Sheet>
  );
}

/** On a new computer it starts with nothing: the connection and the passphrase are typed here. */
function TakeOver({ host, cloud, onClose }: { host: Host; cloud: CloudRecord; onClose: () => void }) {
  const { transport, setRestored } = useFriday();
  const [connection, setConnection] = useState("");
  const [passphrase, setPassphrase] = useState("");
  const [needsConnection, setNeedsConnection] = useState(!cloud.has_connection);
  const [needsPassphrase, setNeedsPassphrase] = useState(!cloud.has_passphrase);
  const [hasTyped, setHasTyped] = useState(false);
  const [found, setFound] = useState<CloudFound>();
  const { busy, error, run } = useChange();
  const close = () => {
    if (hasTyped) void host.cloudPassphrase();
    onClose();
  };
  const look = async () => {
    if (needsConnection) {
      await host.saveKey(CONNECTION, connection);
      setNeedsConnection(false);
      setConnection("");
    }
    if (needsPassphrase) {
      await host.cloudPassphrase(passphrase);
      setHasTyped(true);
    }
    const reply = await transport.request({ type: "find_cloud" });
    if (reply.type !== "cloud_found") return;
    if (!reply.found.there) throw new Error("There’s no copy in the cloud yet.");
    if (!reply.found.there.counts) {
      setNeedsPassphrase(true);
      throw new Error("This computer’s passphrase doesn’t open the copy. Type the one it’s encrypted with.");
    }
    setPassphrase("");
    setFound(reply.found);
  };
  if (!found) {
    return (
      <Sheet title="Take over from the cloud copy" onClose={close}>
        <form
          onSubmit={(event) => {
            event.preventDefault();
            void run(look);
          }}
        >
          <p>
            Friday goes on here with the chats, work and plans of the computer that writes the copy. First
            look at what’s in it: nothing changes yet.
          </p>
          {needsConnection && (
            <Field
              label="Connection"
              type="password"
              mono
              value={connection}
              onChange={setConnection}
              hint="The same as on the other computer. It goes straight to this computer’s keychain."
              autoFocus
            />
          )}
          {needsPassphrase && (
            <Field
              label="The copy’s passphrase"
              type="password"
              value={passphrase}
              onChange={setPassphrase}
              hint="The one of the backups on the other computer. This computer’s backups have it too from then on."
              autoFocus={!needsConnection}
            />
          )}
          <Problem>{error}</Problem>
          <footer>
            <Action onPress={close}>Cancel</Action>
            <Action
              tone="primary"
              type="submit"
              isDisabled={busy || (needsConnection && !connection.trim()) || (needsPassphrase && !passphrase)}
            >
              {busy ? "Looking…" : "Look at the copy"}
            </Action>
          </footer>
        </form>
      </Sheet>
    );
  }
  return (
    <Sheet title="Take over from the cloud copy" onClose={close}>
      <Both found={found} />
      <p>
        This computer goes on with what’s in the cloud. What’s here now is moved aside and not deleted. The
        computer that wrote the copy until now only reads from then on. If it’s still running, look there
        first whether it has sent everything.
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
            run(async () => {
              const reply = await transport.request({ type: "take_over_cloud", seen: found.seen });
              if (reply.type !== "cloud_taken_over") return;
              setRestored({ from: "cloud", folder: reply.aside, unsent: reply.unsent });
              onClose();
            })
          }
        >
          {busy ? "Downloading and checking…" : "Take over"}
        </Action>
      </footer>
    </Sheet>
  );
}

const described = ({ what, label, count, is_deleted }: CloudUnsent) =>
  `${what}${label ? `: ${label}` : ""}${count > 1 ? ` (${count})` : ""}${is_deleted ? ", deleted here" : ""}`;

function NotSent({ onClose }: { onClose: () => void }) {
  const { data, error } = useRead({ type: "list_unsent" }, "unsent");
  return (
    <Sheet title="What wasn’t sent" onClose={onClose}>
      <p>
        Another computer took over before this arrived in the copy. It stays here. If this computer takes over
        again, it’s written to a file first, which Friday never deletes.
      </p>
      <Problem>{error?.message}</Problem>
      <ul aria-label="What wasn’t sent">
        {data?.items.map((item) => (
          <li key={described(item)}>{described(item)}</li>
        ))}
      </ul>
      <footer>
        <Action tone="primary" onPress={onClose}>
          Close
        </Action>
      </footer>
    </Sheet>
  );
}

function Delete({ onClose }: { onClose: () => void }) {
  const { busy, error, send } = useChange();
  return (
    <Sheet title="Delete the cloud copy?" onClose={onClose}>
      <p>It’s deleted in Supabase, and Friday stops sending. What’s on this computer stays.</p>
      <Problem>{error}</Problem>
      <footer>
        <Action onPress={onClose} autoFocus>
          Cancel
        </Action>
        <Action
          tone="danger"
          isDisabled={busy}
          onPress={async () => {
            if (await send({ type: "turn_off_cloud", delete: true })) onClose();
          }}
        >
          Delete the copy
        </Action>
      </footer>
    </Sheet>
  );
}
