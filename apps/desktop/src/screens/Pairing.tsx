// The first thing on a phone, and again when its access was taken away. The code is typed here, in the
// app on the Home Screen: that has a pairing of its own, apart from the browser's.

import { useState } from "react";
import { useChange, useFriday } from "../state/friday";
import type { Phone } from "../transport";
import { Action, Field, Problem } from "../ui/parts";

export function Pairing({ phone }: { phone: Phone }) {
  const [inBrowser, setInBrowser] = useState(false);
  return (
    <main className="offline">
      <div className="offline-body">
        <span className="orb asleep" />
        {phone.isInstalled || inBrowser ? (
          <Code phone={phone} />
        ) : (
          <Install onSkip={() => setInBrowser(true)} />
        )}
      </div>
    </main>
  );
}

function Install({ onSkip }: { onSkip: () => void }) {
  return (
    <>
      <h1>Put Friday on your Home Screen</h1>
      <ol className="steps">
        <li>
          Tap <b>Share</b>. It may be behind the <b>⋯</b> button.
        </li>
        <li>
          Choose <b>Add to Home Screen</b>, leave <b>Open as Web App</b> on, and tap <b>Add</b>.
        </li>
        <li>Open Friday from there, and type the code that your computer shows.</li>
      </ol>
      <Action tone="quiet" onPress={onSkip}>
        Use it in the browser instead
      </Action>
    </>
  );
}

function Code({ phone }: { phone: Phone }) {
  const { retry } = useFriday();
  const [code, setCode] = useState("");
  const { busy, error, run } = useChange();
  return (
    <>
      <h1>Pair this device</h1>
      <p>
        On your computer, open Friday’s Settings, then Devices, and choose <b>Pair a device</b>. Type the code
        that it shows.
      </p>
      <form
        onSubmit={async (event) => {
          event.preventDefault();
          if (await run(() => phone.pair(code))) retry();
        }}
      >
        <Field
          label="Code"
          mono
          value={code}
          onChange={(text) => setCode(text.toUpperCase())}
          placeholder="ABCD-EFGH"
        />
        <Problem>{error}</Problem>
        <footer>
          <Action tone="primary" type="submit" isDisabled={busy || !code.trim()}>
            Pair
          </Action>
        </footer>
      </form>
    </>
  );
}
