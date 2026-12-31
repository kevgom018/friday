import { useFriday, useRead } from "../state/friday";
import { ApprovalCard } from "../ui/ApprovalCard";
import { Empty, Problem, ScreenHeader } from "../ui/parts";
import { NotificationsOffer } from "./Notifications";
import { OldEventsNotice } from "./OldEvents";

export function Approvals() {
  const { data, error } = useRead({ type: "list_approvals" }, "approvals");
  const { phone } = useFriday();
  return (
    <section className="screen" aria-label="Approvals">
      <ScreenHeader title="Approvals" />
      <OldEventsNotice />
      <div className="screen-body narrow">
        <Problem>{error?.message}</Problem>
        {phone && <NotificationsOffer />}
        {data?.items.length === 0 && (
          <Empty title="Nothing is waiting for you">
            When Friday wants to do something outside its own records, it asks here first, whichever client
            the conversation is in.
          </Empty>
        )}
        {data?.items.map((approval) => (
          <ApprovalCard key={approval.id} approval={approval}>
            <a className="aside-link" href={`#/chats/${approval.conversation}`}>
              Open the conversation
            </a>
          </ApprovalCard>
        ))}
      </div>
    </section>
  );
}
