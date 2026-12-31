import { ago, words } from "../format";
import type { Approval } from "../protocol";
import { SOURCE, useChange } from "../state/friday";
import { ToolInput } from "./Details";
import { Action, Problem } from "./parts";

/** Asks for a yes or no. The same card in Approvals and inside the conversation. */
export function ApprovalCard({ approval, children }: { approval: Approval; children?: React.ReactNode }) {
  const { busy, error, send } = useChange();
  const answer = (approve: boolean) =>
    send({ type: "answer_approval", approval: approval.id, approve, source: SOURCE });
  return (
    <article className="approval" aria-label={`Friday wants to: ${words(approval.tool)}`}>
      <header>
        <strong>{words(approval.tool)}?</strong>
        <time className="mono hint" dateTime={approval.requested_at}>
          {ago(approval.requested_at)}
        </time>
      </header>
      {approval.reason && <p className="hint">{approval.reason}</p>}
      <ToolInput input={approval.input} />
      <Problem>{error}</Problem>
      <footer>
        <Action tone="primary" icon="check" isDisabled={busy} onPress={() => answer(true)}>
          Approve
        </Action>
        <Action isDisabled={busy} onPress={() => answer(false)}>
          Decline
        </Action>
        {children}
      </footer>
    </article>
  );
}
