// Friday's replies. Text from a model is not trusted: HTML in it is ignored, links open in
// the browser only when clicked, and one that may have been made up shows where it goes first,
// because an address can carry what's in the conversation to whoever owns the site. Images are never loaded, because just loading one could
// send data to whoever wrote its address.

import { createContext, memo, useContext, useState } from "react";
import ReactMarkdown, { type Components } from "react-markdown";
import remarkGfm from "remark-gfm";
import { useFriday } from "../state/friday";
import { Action, Sheet } from "./parts";

/** The links that the user wrote or a search found, as fridayd says. */
const KnownLinks = createContext<readonly string[]>([]);

/** The whole address, or null if it isn't for the web. */
function webAddress(href: string | undefined) {
  if (!href || !URL.canParse(href)) return null;
  const url = new URL(href);
  return url.protocol === "https:" || url.protocol === "http:" ? url.href : null;
}

function Link({ href, children }: { href?: string; children?: React.ReactNode }) {
  const { host } = useFriday();
  const known = useContext(KnownLinks);
  const [asking, setAsking] = useState(false);
  const address = webAddress(href);
  const open = () => {
    setAsking(false);
    if (!address) return;
    if (host) host.openLink(address).catch(() => {});
    else window.open(address, "_blank", "noreferrer");
  };
  const press = (event: React.MouseEvent) => {
    event.preventDefault();
    // A link that isn't for the web does nothing.
    if (!address) return;
    if (known.includes(address)) open();
    else setAsking(true);
  };
  return (
    <>
      <a
        href={href}
        title={href}
        rel="noreferrer"
        onClick={press}
        // The middle button opens links too.
        onAuxClick={(event) => event.button === 1 && press(event)}
      >
        {children}
      </a>
      {asking && (
        <Sheet title="Open this link?" onClose={() => setAsking(false)}>
          <p className="address mono">{address}</p>
          <p className="hint">
            You didn’t write this address, and Friday can’t tell where it came from. Opening it tells that
            site everything in it.
          </p>
          <footer>
            <Action onPress={() => setAsking(false)}>Cancel</Action>
            <Action tone="primary" onPress={open}>
              Open
            </Action>
          </footer>
        </Sheet>
      )}
    </>
  );
}

const COMPONENTS: Components = {
  a: ({ href, children }) => <Link href={href}>{children}</Link>,
  img: ({ alt, src }) => <span className="hint">[image: {alt || String(src ?? "")}]</span>,
};

const PLUGINS = [remarkGfm];
const NONE: readonly string[] = [];

/** `memo`: a long conversation doesn't parse every reply again for each streamed word. */
export const Markdown = memo(function Markdown({
  text,
  knownLinks = NONE,
}: {
  text: string;
  knownLinks?: readonly string[];
}) {
  return (
    <KnownLinks value={knownLinks}>
      <div className="markdown">
        <ReactMarkdown remarkPlugins={PLUGINS} components={COMPONENTS}>
          {text}
        </ReactMarkdown>
      </div>
    </KnownLinks>
  );
});
