import { useState } from "react";
import { ago, time } from "../format";
import type { Device, Pairing, Remote } from "../protocol";
import { ask, useChange, useFriday, useRead } from "../state/friday";
import { Action, Badge, Field, Problem, Sheet, Toggle } from "../ui/parts";

/** The user's phone, and whether it can reach Friday. Only on the computer that Friday runs on. */
export function Devices() {
  const { data, error } = useRead({ type: "list_devices" }, "devices");
  return (
    <section className="panel" aria-labelledby="devices">
      <h2 id="devices">Devices</h2>
      <p className="hint">
        Use Friday from your phone, through your own Tailscale network. Only devices that you pair here get
        in, and keys, accounts and settings stay on this computer.
      </p>
      <Problem>{error?.message}</Problem>
      {data && <Paired remote={data.remote} />}
    </section>
  );
}

function Paired({ remote }: { remote: Remote }) {
  const { busy, error, send } = useChange();
  const [pairing, setPairing] = useState(false);
  const [revoking, setRevoking] = useState<Device>();
  const { enabled, problem, devices } = remote;
  return (
    <>
      <Toggle
        isSelected={enabled}
        // The address has to be there first.
        onChange={(on) => void send({ type: "set_remote", enabled: on })}
        isDisabled={!enabled && !remote.address}
      >
        Let my devices reach Friday
      </Toggle>
      <Address key={`${remote.address} ${remote.port}`} remote={remote} />
      <Problem>{error ?? (enabled && problem && `Your devices can’t reach Friday: ${problem}`)}</Problem>
      {devices.length > 0 && (
        <ul className="old-events" aria-label="Devices">
          {devices.map((device) => (
            <li key={device.name}>
              <span>
                {device.name}{" "}
                {device.is_connected ? (
                  <Badge tone="ok">connected</Badge>
                ) : (
                  <span className="hint">
                    last used <time dateTime={device.last_seen}>{ago(device.last_seen)}</time>
                  </span>
                )}
                {device.is_notified && <span className="hint"> · gets notifications</span>}
              </span>
              <Action aria-label={`Revoke ${device.name}`} onPress={() => setRevoking(device)}>
                Revoke
              </Action>
            </li>
          ))}
        </ul>
      )}
      <footer>
        <Action isDisabled={busy || !enabled} onPress={() => setPairing(true)}>
          Pair a device
        </Action>
      </footer>
      {pairing && <Pair devices={devices} onClose={() => setPairing(false)} />}
      {revoking && <Revoke device={revoking} onClose={() => setRevoking(undefined)} />}
    </>
  );
}

function Address({ remote }: { remote: Remote }) {
  const [address, setAddress] = useState(remote.address ?? "");
  const [port, setPort] = useState(String(remote.port));
  const { busy, error, send } = useChange();
  const isChanged = address.trim() !== (remote.address ?? "") || Number(port) !== remote.port;
  return (
    <form
      onSubmit={(event) => {
        event.preventDefault();
        void send({
          type: "set_remote",
          ...(address.trim() && { address: address.trim() }),
          ...(Number(port) === remote.port ? {} : { port: Math.max(0, Math.round(Number(port))) }),
        });
      }}
    >
      <div className="field-row">
        <Field
          label="Address"
          mono
          value={address}
          onChange={setAddress}
          placeholder="https://mac.tail1234.ts.net"
          hint="This computer’s name in Tailscale."
        />
        <Field
          label="Port"
          type="number"
          value={port}
          onChange={setPort}
          hint="Where Tailscale finds Friday."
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

function Pair({ devices, onClose }: { devices: Device[]; onClose: () => void }) {
  const [name, setName] = useState("iPhone");
  const [pairing, setPairing] = useState<Pairing>();
  const { transport } = useFriday();
  const { busy, error, run } = useChange();
  const isPaired = pairing && devices.some((device) => device.name === pairing.name);
  const close = () => {
    if (pairing && !isPaired) void run(() => transport.request({ type: "cancel_pairing" }));
    onClose();
  };
  if (isPaired) {
    return (
      <Sheet title={`${pairing.name} is paired`} onClose={close}>
        <p>You can put it away: this screen isn’t needed any more.</p>
        <footer>
          <Action tone="primary" onPress={close}>
            Done
          </Action>
        </footer>
      </Sheet>
    );
  }
  if (pairing) {
    return (
      <Sheet title={`Pair ${pairing.name}`} onClose={close}>
        <ol className="steps">
          <li>
            Scan this with its camera, or open <span className="mono">{pairing.address}</span> in Safari.
          </li>
          <li>Tap Share, then Add to Home Screen, and open Friday from there.</li>
          <li>Type this code.</li>
        </ol>
        <div className="pairing">
          <Qr rows={pairing.qr} />
          <p className="code mono">{pairing.code}</p>
        </div>
        <p className="hint">It works once, until {time(new Date(pairing.expires_at))}.</p>
        <footer>
          <Action onPress={close}>Cancel</Action>
        </footer>
      </Sheet>
    );
  }
  return (
    <Sheet title="Pair a device" onClose={close}>
      <form
        onSubmit={(event) => {
          event.preventDefault();
          void run(async () =>
            setPairing((await ask(transport, { type: "pair_device", name: name.trim() }, "pairing")).pairing),
          );
        }}
      >
        <Field
          label="Name"
          value={name}
          onChange={setName}
          hint="What it does is signed with this name."
          autoFocus
        />
        <Problem>{error}</Problem>
        <footer>
          <Action onPress={close}>Cancel</Action>
          <Action tone="primary" type="submit" isDisabled={busy || !name.trim()}>
            Show the code
          </Action>
        </footer>
      </form>
    </Sheet>
  );
}

/** Always dark on white, with the margin that cameras need. */
function Qr({ rows }: { rows: string[] }) {
  const margin = 4;
  const size = rows.length + 2 * margin;
  const squares = rows.flatMap((row, y) =>
    [...row].flatMap((dot, x) => (dot === "1" ? [`M${x + margin} ${y + margin}h1v1h-1z`] : [])),
  );
  return (
    <svg className="qr" viewBox={`0 0 ${size} ${size}`} role="img" aria-label="The address, to scan">
      <rect width={size} height={size} fill="#fff" />
      <path d={squares.join("")} fill="#000" />
    </svg>
  );
}

function Revoke({ device, onClose }: { device: Device; onClose: () => void }) {
  const { busy, error, send } = useChange();
  return (
    <Sheet title={`Take away ${device.name}’s access?`} onClose={onClose}>
      <p>It’s out at once, also if it’s using Friday now. To come back, it has to be paired again.</p>
      <Problem>{error}</Problem>
      <footer>
        <Action onPress={onClose} autoFocus>
          Cancel
        </Action>
        <Action
          tone="danger"
          isDisabled={busy}
          onPress={async () => {
            if (await send({ type: "revoke_device", device: device.name })) onClose();
          }}
        >
          Revoke
        </Action>
      </footer>
    </Sheet>
  );
}
