// ⌘K: go anywhere, or just ask.

import { useState } from "react";
import {
  Autocomplete,
  Dialog,
  Header,
  Input,
  Menu,
  MenuItem,
  MenuSection,
  Modal,
  ModalOverlay,
  SearchField,
} from "react-aria-components";
import { titleOf } from "../format";
import { NEW_GOAL, NEW_TASK } from "../screens/Work";
import { useFriday, useRead } from "../state/friday";
import { go, SCREENS, type Screen } from "../state/route";
import { Icon, type IconName } from "./icons";

export const SCREEN_NAMES: Record<Screen, string> = {
  chats: "Chats",
  work: "Work board",
  schedule: "Schedule",
  approvals: "Approvals",
  audit: "Audit",
  settings: "Settings",
};

type Command = { id: string; label: string; icon: IconName; run: () => void };

const COMMANDS: Command[] = [
  { id: "new-chat", label: "New chat", icon: "plus", run: () => go("chats") },
  { id: "new-task", label: "New task", icon: "plus", run: () => go("work", NEW_TASK) },
  { id: "new-goal", label: "New goal", icon: "plus", run: () => go("work", NEW_GOAL) },
  ...SCREENS.map((screen) => ({
    id: screen,
    label: SCREEN_NAMES[screen],
    icon: screen,
    run: () => go(screen),
  })),
];

export function Palette({ onClose }: { onClose: () => void }) {
  const { say } = useFriday();
  const [typed, setTyped] = useState("");
  const text = typed.trim();
  const { data } = useRead(
    { type: "list_conversations", limit: 6, search: text || undefined, include_archived: false },
    "conversations",
  );
  const commands = COMMANDS.filter(({ label }) => label.toLowerCase().includes(text.toLowerCase()));
  const chats = data?.items ?? [];
  const act = (run: () => void) => () => {
    onClose();
    run();
  };
  return (
    <ModalOverlay className="overlay top" isOpen onOpenChange={(open) => !open && onClose()} isDismissable>
      <Modal className="palette">
        <Dialog aria-label="Go to, or ask Friday">
          <Autocomplete inputValue={typed} onInputChange={setTyped}>
            <SearchField aria-label="Go to, or ask Friday" autoFocus>
              <Input placeholder="Go to, or ask Friday…" />
            </SearchField>
            <Menu className="menu" aria-label="Results">
              {commands.length > 0 && (
                <MenuSection>
                  <Header>Go to</Header>
                  {commands.map(({ id, label, icon, run }) => (
                    <MenuItem key={id} id={id} textValue={label} className="menu-item" onAction={act(run)}>
                      <Icon name={icon} />
                      {label}
                    </MenuItem>
                  ))}
                </MenuSection>
              )}
              {text && (
                <MenuSection>
                  <Header>Ask</Header>
                  <MenuItem
                    id="ask"
                    textValue={`Ask Friday: ${text}`}
                    className="menu-item"
                    onAction={act(() => void say(text, undefined, (id) => go("chats", id)))}
                  >
                    <Icon name="send" />
                    <span>
                      Ask Friday: <b>{text}</b>
                    </span>
                  </MenuItem>
                </MenuSection>
              )}
              {chats.length > 0 && (
                <MenuSection>
                  <Header>Chats</Header>
                  {chats.map(({ id, title }) => (
                    <MenuItem
                      key={id}
                      id={id}
                      textValue={titleOf({ title })}
                      className="menu-item"
                      onAction={act(() => go("chats", id))}
                    >
                      <Icon name="chats" />
                      {titleOf({ title })}
                    </MenuItem>
                  ))}
                </MenuSection>
              )}
            </Menu>
          </Autocomplete>
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
