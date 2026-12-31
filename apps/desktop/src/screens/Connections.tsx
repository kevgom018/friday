import { useEffect, useState } from "react";
import { ago, words } from "../format";
import type { Integration, IntegrationState } from "../protocol";
import { useChange, useFriday, useRead } from "../state/friday";
import { Action, Badge, Field, Problem, Sheet } from "../ui/parts";

/** The user's accounts and the other services Friday can use, and how each is doing. */
export function Connections() {
  const { data, error } = useRead({ type: "list_integrations" }, "integrations");
  return (
    <section className="panel" aria-labelledby="connections">
      <h2 id="connections">Connections</h2>
      <Problem>{error?.message}</Problem>
      <p className="hint">
        Friday only reads your accounts. Other services go in friday.toml, under{" "}
        <code>[integrations.name]</code>.
      </p>
      <ul className="connections">
        {data?.items.map((integration) => (
          <Connection key={integration.name} integration={integration} />
        ))}
      </ul>
    </section>
  );
}

const STATES: Record<IntegrationState, { tone: "ok" | "bad" | "idle"; label: string }> = {
  connected: { tone: "ok", label: "connected" },
  failing: { tone: "bad", label: "not working" },
  disconnected: { tone: "idle", label: "not connected" },
};

function Connection({ integration }: { integration: Integration }) {
  const { name, account, state, problem, last_refresh, tools } = integration;
  const { host } = useFriday();
  const [signingIn, setSigningIn] = useState(false);
  const { busy, error, send } = useChange();
  const title = words(name.replaceAll("-", " "));
  const { tone, label } = STATES[state];
  return (
    <li aria-label={title} aria-busy={busy}>
      <header>
        <strong>{title}</strong>
        <Badge tone={tone}>{label}</Badge>
        {state !== "disconnected" && (
          <span className="hint">
            {/* Google's events and mail reach Friday without tools of its own. */}
            {(tools > 0 || !account) && (tools === 1 ? "1 tool · " : `${tools} tools · `)}
            {last_refresh && (
              <>
                last refresh <time dateTime={last_refresh}>{ago(last_refresh)}</time>
              </>
            )}
          </span>
        )}
      </header>
      {/* What just went wrong here says more than what was wrong before. */}
      <Problem>{error ?? problem}</Problem>
      <footer>
        {state === "disconnected" ? (
          <Action
            tone="primary"
            isDisabled={busy}
            aria-label={`Connect ${title}`}
            // Signing in uses this computer's keychain.
            onPress={() =>
              account && host ? setSigningIn(true) : send({ type: "connect_integration", name })
            }
          >
            {busy ? "Connecting…" : "Connect"}
          </Action>
        ) : (
          <>
            {account && host && state === "failing" && (
              <Action
                tone="primary"
                isDisabled={busy}
                aria-label={`Sign in to ${title} again`}
                onPress={() => setSigningIn(true)}
              >
                Sign in again
              </Action>
            )}
            <Action
              isDisabled={busy}
              aria-label={`Refresh ${title}`}
              onPress={() => send({ type: "refresh_integration", name })}
            >
              Refresh
            </Action>
            <Action
              tone="danger"
              isDisabled={busy}
              aria-label={`Disconnect ${title}`}
              onPress={() => send({ type: "disconnect_integration", name })}
            >
              Disconnect
            </Action>
          </>
        )}
      </footer>
      {signingIn && <SignIn name={name} title={title} onClose={() => setSigningIn(false)} />}
    </li>
  );
}

type SignInProps = { name: string; title: string; onClose: () => void };

function SignIn(props: SignInProps) {
  switch (props.name) {
    case "moodle":
      return <MoodleSignIn {...props} />;
    case "outlook":
      return <OutlookSignIn {...props} />;
    default:
      return <BrowserSignIn {...props} />;
  }
}

/** What the user has to create once, before Friday can ask to read the account. */
const CLIENTS: Record<string, { steps: React.ReactNode; page: string; hasSecret: boolean }> = {
  outlook: {
    page: "https://entra.microsoft.com/#view/Microsoft_AAD_RegisteredApps/ApplicationsListBlade",
    hasSecret: false,
    steps: (
      <>
        Friday reads Outlook through a client of your own. Register one with Microsoft for any organization,
        with the redirect address <code>http://localhost</code> for desktop apps, and copy its Application
        (client) ID here. That takes an Azure account.
      </>
    ),
  },
  google: {
    hasSecret: true,
    page: "https://console.cloud.google.com/auth/overview/personal",
    steps: (
      <>
        Friday reads Google through a client of your own. Create one in Google Cloud for a Desktop app, and
        copy its ID and secret here: Google shows the secret only once. Then enable the Gmail API and the
        Google Calendar API in its API library.
      </>
    ),
  },
};

/** The user agrees in their browser, which tells Friday by itself. */
function BrowserSignIn({ name, title, onClose }: SignInProps) {
  const { host, transport } = useFriday();
  const [hasClient, setHasClient] = useState<boolean | null>(null);
  const [id, setId] = useState("");
  const [secret, setSecret] = useState("");
  const [waiting, setWaiting] = useState(false);
  const { busy, error, run } = useChange();
  useEffect(() => {
    // If the keychain can't say, asking again does no harm.
    host?.hasClient(name).then(setHasClient, () => setHasClient(false));
  }, [host, name]);
  if (!host) return null;
  const client = CLIENTS[name];
  const hasSecret = client?.hasSecret ?? true;
  const isGiven = id.trim() && (secret.trim() || !hasSecret);
  const close = () => {
    if (waiting) void host.cancelSignIn();
    onClose();
  };
  return (
    <Sheet title={`Sign in to ${title}`} onClose={close}>
      <form
        onSubmit={async (event) => {
          event.preventDefault();
          const connected = await run(async () => {
            setWaiting(true);
            try {
              await host.signIn(name, hasClient ? null : { id: id.trim(), secret: secret.trim() || null });
            } finally {
              setWaiting(false);
            }
            setHasClient(true);
            setSecret("");
            await transport.request({ type: "connect_integration", name });
          });
          if (connected) onClose();
        }}
      >
        {hasClient === false && (
          <>
            <p className="hint">{client?.steps}</p>
            {client && (
              <Action onPress={() => run(() => host.openLink(client.page))}>Create the client</Action>
            )}
            <Field label="Client ID" mono value={id} onChange={setId} />
            {hasSecret && (
              <Field
                label="Client secret"
                type="password"
                mono
                value={secret}
                onChange={setSecret}
                hint="It goes straight to this computer’s keychain."
              />
            )}
          </>
        )}
        <p>
          {waiting
            ? "Waiting for you to finish in the browser…"
            : `You sign in on ${title}’s own page. Allow everything it asks for: Friday can only read.`}
        </p>
        <Problem>{error}</Problem>
        <footer>
          {hasClient && !busy && <Action onPress={() => setHasClient(false)}>Use another client</Action>}
          <Action onPress={close}>Cancel</Action>
          <Action
            tone="primary"
            type="submit"
            isDisabled={busy || hasClient === null || (!hasClient && !isGiven)}
          >
            {waiting ? "Waiting…" : busy ? "Connecting…" : "Sign in"}
          </Action>
        </footer>
      </form>
    </Sheet>
  );
}

/** Two ways: a link to the calendar, or Microsoft's sign-in, which most universities must approve. */
function OutlookSignIn(props: SignInProps) {
  const { name, title, onClose } = props;
  const { host, transport } = useFriday();
  const [withMicrosoft, setWithMicrosoft] = useState(false);
  const [link, setLink] = useState("");
  // Saved, but connecting failed: it can be tried again without pasting it again.
  const [saved, setSaved] = useState(false);
  const { busy, error, run } = useChange();
  if (!host) return null;
  if (withMicrosoft) return <BrowserSignIn {...props} />;
  const pasted = link.trim();
  return (
    <Sheet title={`Connect ${title}`} onClose={onClose}>
      <form
        onSubmit={async (event) => {
          event.preventDefault();
          const connected = await run(async () => {
            if (pasted) {
              await host.saveCalendarLink(pasted);
              setSaved(true);
              setLink("");
            }
            await transport.request({ type: "connect_integration", name });
          });
          if (connected) onClose();
        }}
      >
        <ol className="steps">
          <li>
            <p>In Outlook on the web, open Settings → Calendar → Shared calendars.</p>
          </li>
          <li>
            <p>Publish your calendar with all its details, and copy the ICS link.</p>
          </li>
          <li>
            <Field
              label="Calendar link"
              type="password"
              mono
              value={link}
              onChange={setLink}
              placeholder="https://outlook.office365.com/…/calendar.ics"
              hint="It goes straight to this computer’s keychain. It opens your calendar, so don’t share it."
            />
          </li>
        </ol>
        <p className="hint">
          The link has your calendar only. Microsoft’s sign-in has your mail too, but most universities have
          to approve it.
        </p>
        <Problem>{error}</Problem>
        <footer>
          <Action isDisabled={busy} onPress={() => setWithMicrosoft(true)}>
            Sign in with Microsoft
          </Action>
          <Action onPress={onClose}>Cancel</Action>
          <Action tone="primary" type="submit" isDisabled={busy || !(pasted || saved)}>
            {busy ? "Connecting…" : "Connect"}
          </Action>
        </footer>
      </form>
    </Sheet>
  );
}

/** The user signs in in their browser, and brings back the link that ends on. */
function MoodleSignIn({ name, title, onClose }: SignInProps) {
  const { host, transport } = useFriday();
  const [link, setLink] = useState("");
  // Saved, but connecting failed (offline, say): it can be tried again without signing in.
  const [saved, setSaved] = useState(false);
  const { busy, error, run } = useChange();
  if (!host) return null;
  const pasted = link.trim();
  return (
    <Sheet title={`Sign in to ${title}`} onClose={onClose}>
      <form
        onSubmit={async (event) => {
          event.preventDefault();
          const connected = await run(async () => {
            if (pasted) {
              await host.finishSignIn(pasted);
              setSaved(true);
              setLink("");
            }
            await transport.request({ type: "connect_integration", name });
          });
          if (connected) onClose();
        }}
      >
        <ol className="steps">
          <li>
            <p>Sign in on {title}’s own page. Friday never sees your password.</p>
            <Action isDisabled={busy} onPress={() => run(() => host.beginSignIn())}>
              Open {title}
            </Action>
          </li>
          <li>
            <p>The page ends with a link that opens the app. Right-click it and copy its address.</p>
          </li>
          <li>
            <Field
              label="Link"
              type="password"
              mono
              value={link}
              onChange={setLink}
              placeholder="friday://token=…"
              hint="It goes straight to this computer’s keychain. It opens your account, so don’t share it."
            />
          </li>
        </ol>
        <Problem>{error}</Problem>
        <footer>
          <Action onPress={onClose}>Cancel</Action>
          <Action tone="primary" type="submit" isDisabled={busy || !(pasted || saved)}>
            {busy ? "Connecting…" : "Connect"}
          </Action>
        </footer>
      </form>
    </Sheet>
  );
}
