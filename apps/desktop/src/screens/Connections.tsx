import { useEffect, useState } from "react";
import { ago, words } from "../format";
import type {
  AccountCalendar,
  ChosenMailAccount,
  Integration,
  IntegrationState,
  MailAccount,
} from "../protocol";
import { useChange, useFriday, useRead } from "../state/friday";
import type { Request } from "../transport";
import { Action, Badge, Choice, Field, Problem, Sheet, Toggle } from "../ui/parts";
import { OldEventsLine } from "./OldEvents";

/** The user's accounts and the other services Friday can use, and how each is doing. */
export function Connections() {
  const { host } = useFriday();
  const { data, error } = useRead({ type: "list_integrations" }, "integrations");
  return (
    <section className="panel" aria-labelledby="connections">
      <h2 id="connections">Connections</h2>
      <Problem>{error?.message}</Problem>
      <p className="hint">
        Friday only reads these accounts.
        {host && (
          <>
            {" "}
            Other services go in friday.toml, under <code>[integrations.name]</code>.
          </>
        )}
      </p>
      <ul className="connections">
        {data?.items.map((integration) => (
          <Connection key={integration.name} integration={integration} />
        ))}
        <PlanCopy />
      </ul>
    </section>
  );
}

/** Writing the plan to Google Calendar. It has a sign-in of its own, so what only reads the
 * account never holds one that can write. */
function PlanCopy() {
  const { data } = useRead({ type: "get_plan" }, "plan");
  const { host } = useFriday();
  const [signingIn, setSigningIn] = useState(false);
  const { busy, error, send } = useChange();
  if (!data) return null;
  const { calendar } = data.plan;
  const title = "Plan in Google Calendar";
  const turn = (on: boolean) => send({ type: "set_plan_calendar", on });
  return (
    <li aria-label={title} aria-busy={busy}>
      <header>
        <strong>{title}</strong>
        <Badge tone={calendar ? (calendar.problem ? "bad" : "ok") : "idle"}>
          {calendar ? (calendar.problem ? "not working" : "on") : "off"}
        </Badge>
        {calendar?.synced_at && (
          <span className="hint">
            up to date <time dateTime={calendar.synced_at}>{ago(calendar.synced_at)}</time>
          </span>
        )}
      </header>
      <p className="hint">
        Writes the blocks you approve to a calendar called Friday, which you make in Google Calendar. She
        writes nowhere else, deletes the event of a block that goes out of the plan, and follows what you move
        or delete there. To see that at once, open the Schedule or refresh Google.
      </p>
      <Problem>{error ?? calendar?.problem}</Problem>
      {calendar && <OldEventsLine calendar={calendar} />}
      {host && (
        <footer>
          {calendar ? (
            <>
              {calendar.problem && (
                <Action
                  tone="primary"
                  isDisabled={busy}
                  aria-label="Sign in again to write the plan"
                  onPress={() => setSigningIn(true)}
                >
                  Sign in again
                </Action>
              )}
              {calendar.problem && (
                <Action isDisabled={busy} aria-label="Try to write the plan again" onPress={() => turn(true)}>
                  Try again
                </Action>
              )}
              <Action isDisabled={busy} aria-label="Stop writing the plan" onPress={() => turn(false)}>
                Turn off
              </Action>
            </>
          ) : (
            <Action
              tone="primary"
              isDisabled={busy}
              aria-label="Write the plan to Google Calendar"
              onPress={() => setSigningIn(true)}
            >
              {busy ? "Turning on…" : "Turn on"}
            </Action>
          )}
        </footer>
      )}
      {signingIn && (
        <BrowserSignIn
          name="google-plan"
          title="Google"
          onClose={() => setSigningIn(false)}
          then={{ type: "set_plan_calendar", on: true }}
          warning="Google says that Friday can change events in all your calendars, because it has nothing narrower. She only writes to the one called Friday, and only deletes events she made."
        />
      )}
    </li>
  );
}

const STATES: Record<IntegrationState, { tone: "ok" | "bad" | "idle"; label: string }> = {
  connected: { tone: "ok", label: "connected" },
  failing: { tone: "bad", label: "not working" },
  disconnected: { tone: "idle", label: "not connected" },
};

function Connection({ integration }: { integration: Integration }) {
  const { name, account, state, problem, last_refresh, tools, calendars, held_back, mail_account } =
    integration;
  const { host } = useFriday();
  const [signingIn, setSigningIn] = useState(false);
  const [leaving, setLeaving] = useState(false);
  const { busy, error, send } = useChange();
  const isMail = name === "mail";
  // On the phone, "this Mac" would be the wrong one.
  const title = isMail ? `Mail on ${host ? "this" : "your"} Mac` : words(name.replaceAll("-", " "));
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
      {host && calendars && <CalendarsLine name={name} title={title} calendars={calendars} />}
      {mail_account && (
        <MailLine account={mail_account} onChange={host ? () => setSigningIn(true) : undefined} />
      )}
      {held_back && (
        <p className="hint">
          {title} no longer lets programs like Friday read{" "}
          {held_back === 1
            ? "1 event that it did before. It stays"
            : `${held_back} events that it did before. They stay`}{" "}
          here as Friday last saw {held_back === 1 ? "it" : "them"}, so check {title} for changes.
        </p>
      )}
      <footer>
        {state === "disconnected" ? (
          host && (
            <Action
              tone="primary"
              isDisabled={busy}
              aria-label={`Connect ${title}`}
              // Signing in uses this computer's keychain.
              onPress={() => (account ? setSigningIn(true) : send({ type: "connect_integration", name }))}
            >
              {busy ? "Connecting…" : "Connect"}
            </Action>
          )
        ) : (
          <>
            {account && !isMail && host && state === "failing" && (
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
            {host && (
              <Action
                tone="danger"
                isDisabled={busy}
                aria-label={`Disconnect ${title}`}
                onPress={() =>
                  name === FORGOTTEN ? setLeaving(true) : send({ type: "disconnect_integration", name })
                }
              >
                Disconnect
              </Action>
            )}
          </>
        )}
      </footer>
      {signingIn && <SignIn name={name} title={title} onClose={() => setSigningIn(false)} />}
      {leaving && <Disconnect name={name} title={title} onClose={() => setLeaving(false)} />}
    </li>
  );
}

/** The account whose copies go when it's disconnected. */
const FORGOTTEN = "google";

type SheetProps = { name: string; title: string; onClose: () => void };

/** Says what goes with it first. The chats stay, so they're here to delete. */
function Disconnect({ name, title, onClose }: SheetProps) {
  const { data, error: unread } = useRead({ type: "preview_disconnect", name }, "disconnect_preview", {
    onReturn: true,
  });
  const { busy, error, send } = useChange();
  const [deleted, setDeleted] = useState<string[]>([]);
  const chats = data?.chats.filter((chat) => !deleted.includes(chat.id)) ?? [];
  return (
    <Sheet title={`Disconnect ${title}?`} onClose={onClose}>
      {data && (
        <p>
          {data.events === 1
            ? `The event that Friday copied from ${title} is deleted from Friday`
            : `The ${data.events} events that Friday copied from ${title} are deleted from Friday`}
          {data.with_notes > 0 &&
            (data.with_notes === 1
              ? ", with your notes on one of them"
              : `, with your notes on ${data.with_notes} of them`)}
          . Nothing changes in {title} itself.
        </p>
      )}
      {data?.stops_plan_copy && (
        <p>
          {title} takes back everything that it allowed Friday, so the copy of your plan there probably stops
          too. If it does, sign in again in Plan in Google Calendar.
        </p>
      )}
      {chats.length > 0 && (
        <>
          <p>Friday read something from {title} in these chats. They stay unless you delete them:</p>
          <ul className="old-events" aria-label="Chats">
            {chats.map((chat) => {
              const called = chat.title ?? "Untitled chat";
              return (
                <li key={chat.id}>
                  <span>{called}</span>
                  <Action
                    tone="danger"
                    isDisabled={busy}
                    aria-label={`Delete the chat ${called}`}
                    onPress={async () => {
                      if (await send({ type: "delete_conversation", conversation: chat.id }))
                        setDeleted((before) => [...before, chat.id]);
                    }}
                  >
                    Delete
                  </Action>
                </li>
              );
            })}
          </ul>
        </>
      )}
      <Problem>{error ?? unread?.message}</Problem>
      <footer>
        <Action onPress={onClose} autoFocus>
          Cancel
        </Action>
        <Action
          tone="danger"
          isDisabled={busy || !data}
          onPress={async () => {
            if (await send({ type: "disconnect_integration", name })) onClose();
          }}
        >
          Disconnect
        </Action>
      </footer>
    </Sheet>
  );
}

/** Which account in the Mail app Friday reads. */
function MailLine({ account, onChange }: { account: ChosenMailAccount; onChange?: () => void }) {
  return (
    <div className="notice-line">
      <p className="hint">
        Reading {account.name}
        {account.is_outlook && ", your Outlook mail"}. Friday looks only when you ask about your mail.
      </p>
      {onChange && <Action onPress={onChange}>Change account</Action>}
    </div>
  );
}

type CalendarsProps = { name: string; title: string; calendars: AccountCalendar[] };

function CalendarsLine({ name, title, calendars }: CalendarsProps) {
  const [open, setOpen] = useState(false);
  const chosen = calendars.filter((calendar) => calendar.chosen).length;
  return (
    <div className="notice-line">
      <p className="hint">
        Reading {chosen} of {calendars.length === 1 ? "1 calendar" : `${calendars.length} calendars`}.
      </p>
      <Action onPress={() => setOpen(true)}>Choose calendars</Action>
      {open && (
        <ChooseCalendars name={name} title={title} calendars={calendars} onClose={() => setOpen(false)} />
      )}
    </div>
  );
}

/** Google doesn't tell programs like Friday which calendars the user keeps visible there. */
function ChooseCalendars({ name, title, calendars, onClose }: CalendarsProps & SheetProps) {
  const [chosen, setChosen] = useState(() => calendars.filter((one) => one.chosen).map((one) => one.id));
  const { busy, error, send } = useChange();
  const leftOut = calendars.some((one) => one.chosen && !chosen.includes(one.id));
  return (
    <Sheet title={`Calendars in ${title}`} onClose={onClose}>
      <p className="hint">
        Friday reads the ones that are on. A new calendar stays off until you turn it on here.
      </p>
      <ul className="calendars" aria-label="Calendars">
        {calendars.map(({ id, name: called, busy_only }) => (
          <li key={id}>
            {busy_only ? (
              <span className="hint">
                {called} only shows when somebody is busy, so there’s nothing to read.
              </span>
            ) : (
              <Toggle
                isSelected={chosen.includes(id)}
                onChange={(on) =>
                  setChosen((before) => (on ? [...before, id] : before.filter((one) => one !== id)))
                }
              >
                {called}
              </Toggle>
            )}
          </li>
        ))}
      </ul>
      {leftOut && <p>The events of a calendar that you turn off leave the Schedule.</p>}
      <p className="hint">
        With an account from a school or a company, {title} can leave out events that somebody outside it
        made, without telling Friday.
      </p>
      <Problem>{error}</Problem>
      <footer>
        <Action onPress={onClose}>Cancel</Action>
        <Action
          tone="primary"
          isDisabled={busy}
          onPress={async () => {
            if (await send({ type: "choose_calendars", name, calendars: chosen })) onClose();
          }}
        >
          {busy ? "Reading…" : "Save"}
        </Action>
      </footer>
    </Sheet>
  );
}

type SignInProps = { name: string; title: string; onClose: () => void };

function SignIn(props: SignInProps) {
  switch (props.name) {
    case "moodle":
      return <MoodleSignIn {...props} />;
    case "outlook":
      return <OutlookSignIn {...props} />;
    case "mail":
      return <ChooseMailAccount {...props} />;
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
  "google-plan": {
    hasSecret: true,
    page: "https://console.cloud.google.com/auth/overview/personal?apis=ws,wsmcp,tasksmcp&clientType=desktop&isAgent=true",
    steps: (
      <>
        First, make a calendar called Friday in Google Calendar. Then, in the Google Cloud project you already
        have for Friday, create a second client for a Desktop app, this one for an AI-powered agent, and copy
        its ID and secret here. The page also turns on the Google Calendar MCP API, which it needs.
      </>
    ),
  },
  google: {
    hasSecret: true,
    page: "https://console.cloud.google.com/auth/overview/personal?apis=ws,wsmcp,tasksmcp&clientType=desktop&isAgent=true",
    steps: (
      <>
        Friday reads Google through a client of your own. On Google’s page, choose or create a project, and
        create a client for a Desktop app, for an AI-powered agent. Copy its ID and secret here: Google shows
        the secret only once. The page also turns on the APIs that Friday needs.
      </>
    ),
  },
};

/** The user agrees in their browser, which tells Friday by itself. */
function BrowserSignIn({
  name,
  title,
  onClose,
  then = { type: "connect_integration", name },
  warning,
}: SignInProps & { then?: Request; warning?: string }) {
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
            await transport.request(then);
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
            : `You sign in on ${title}’s own page. Allow everything it asks for${warning ? "." : ": Friday can only read."}`}
        </p>
        {warning && <p className="hint">{warning}</p>}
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
          to approve it. If you have the mail in the Mail app on this Mac, keep the link and connect Mail on
          this Mac too.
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

/** Mail has done the signing in, so the user only says which account Friday may read. */
function ChooseMailAccount({ title, onClose }: SignInProps) {
  const { transport } = useFriday();
  const [accounts, setAccounts] = useState<MailAccount[]>();
  const [chosen, setChosen] = useState<MailAccount>();
  const [isOutlook, setIsOutlook] = useState(false);
  const { busy, error, run, send } = useChange();
  const choose = (account?: MailAccount) => {
    setChosen(account);
    setIsOutlook(account?.is_outlook ?? false);
  };
  const look = () =>
    run(async () => {
      const reply = await transport.request({ type: "list_mail_accounts" });
      if (reply.type !== "mail_accounts") return;
      setAccounts(reply.items);
      const { items } = reply;
      choose(items.find((one) => one.chosen) ?? items.find((one) => one.is_outlook) ?? items[0]);
    });
  return (
    <Sheet title={title} onClose={onClose}>
      <p>
        Friday can read one account that you have in Apple’s Mail app. She only reads, and never looks at the
        others.
      </p>
      {!accounts && (
        <p className="hint">
          {busy
            ? "Asking Mail… If macOS asks whether fridayd may control Mail, choose Allow."
            : "This opens Mail if it’s closed. The first time, macOS asks whether fridayd may control Mail: choose Allow."}
        </p>
      )}
      {accounts && !chosen && <p>Mail has no account that’s turned on. Add one in Mail’s settings first.</p>}
      {accounts && chosen && (
        <>
          <Choice
            label="Account"
            value={chosen.id}
            options={accounts.map(({ id, name }) => ({ id, label: name }))}
            onChange={(id) => choose(accounts.find((one) => one.id === id))}
          />
          <Toggle isSelected={isOutlook} onChange={setIsOutlook}>
            This is my Outlook mail
          </Toggle>
          <p className="hint">Then Friday looks here when you ask about your Outlook email.</p>
        </>
      )}
      <Problem>{error}</Problem>
      <footer>
        <Action onPress={onClose}>Cancel</Action>
        {chosen ? (
          <Action
            tone="primary"
            isDisabled={busy}
            onPress={async () => {
              const message = {
                type: "choose_mail_account",
                account: chosen.id,
                is_outlook: isOutlook,
              } as const;
              if (await send(message)) onClose();
            }}
          >
            {busy ? "Connecting…" : "Read this account"}
          </Action>
        ) : (
          <Action tone="primary" isDisabled={busy} onPress={look}>
            {busy ? "Asking…" : accounts ? "Look again" : "Show the accounts in Mail"}
          </Action>
        )}
      </footer>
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
