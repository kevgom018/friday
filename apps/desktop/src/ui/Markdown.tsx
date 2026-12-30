// Friday's replies. Text from a model is not trusted: HTML in it is ignored, links open in
// the browser only when clicked, and images are never loaded, because just loading one could
// send data to whoever wrote its address.

import { memo } from "react";
import ReactMarkdown, { type Components } from "react-markdown";
import remarkGfm from "remark-gfm";
import { useFriday } from "../state/friday";

function Link({ href, children }: { href?: string; children?: React.ReactNode }) {
  const { host } = useFriday();
  return (
    <a
      href={href}
      title={href}
      target="_blank"
      rel="noreferrer"
      onClick={(event) => {
        if (!host || !href) return;
        event.preventDefault();
        // A link that isn't for the web is refused, and there's nothing more to say about it.
        host.openLink(href).catch(() => {});
      }}
    >
      {children}
    </a>
  );
}

const COMPONENTS: Components = {
  a: ({ href, children }) => <Link href={href}>{children}</Link>,
  img: ({ alt, src }) => <span className="hint">[image: {alt || String(src ?? "")}]</span>,
};

const PLUGINS = [remarkGfm];

/** `memo`: a long conversation doesn't parse every reply again for each streamed word. */
export const Markdown = memo(function Markdown({ text }: { text: string }) {
  return (
    <div className="markdown">
      <ReactMarkdown remarkPlugins={PLUGINS} components={COMPONENTS}>
        {text}
      </ReactMarkdown>
    </div>
  );
});
