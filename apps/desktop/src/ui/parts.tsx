// Building blocks shared by the screens. React Aria supplies the behavior (keyboard, focus,
// screen readers); styles.css supplies the look.

import type { ReactNode } from "react";
import {
  Button,
  type ButtonProps,
  Dialog,
  FieldError,
  Heading,
  Input,
  Label,
  ListBox,
  ListBoxItem,
  Menu,
  MenuItem,
  MenuTrigger,
  Modal,
  ModalOverlay,
  Popover,
  Select,
  SelectValue,
  Switch,
  Text,
  TextArea,
  TextField,
} from "react-aria-components";
import { Icon, type IconName } from "./icons";

type ActionProps = Omit<ButtonProps, "className" | "children"> & {
  children: ReactNode;
  tone?: "primary" | "quiet" | "danger";
  icon?: IconName;
};

export function Action({ tone, icon, children, ...props }: ActionProps) {
  return (
    <Button {...props} className={`action ${tone ?? ""}`}>
      {icon && <Icon name={icon} />}
      {children}
    </Button>
  );
}

/** A button with only an icon, so it needs a spoken name. */
export function IconAction({
  icon,
  label,
  ...props
}: Omit<ButtonProps, "className" | "children"> & { icon: IconName; label: string }) {
  return (
    <Button {...props} aria-label={label} className="icon-action">
      <Icon name={icon} />
    </Button>
  );
}

type MoreProps = { items: { label: string; onAction: () => void; tone?: "danger" }[] };

/** What a narrow screen has no room for. */
export function More({ items }: MoreProps) {
  return (
    <MenuTrigger>
      <IconAction icon="more" label="More" />
      <Popover className="popover small">
        <Menu className="menu">
          {items.map(({ label, onAction, tone = "" }) => (
            <MenuItem key={label} className={`menu-item ${tone}`} onAction={onAction}>
              {label}
            </MenuItem>
          ))}
        </Menu>
      </Popover>
    </MenuTrigger>
  );
}

type FieldProps = {
  label: string;
  value: string;
  onChange: (value: string) => void;
  type?: string;
  hint?: ReactNode;
  long?: boolean;
  mono?: boolean;
  autoFocus?: boolean;
  isRequired?: boolean;
  placeholder?: string;
};

export function Field({ label, hint, long, mono, placeholder, ...props }: FieldProps) {
  return (
    <TextField {...props} className="field" autoComplete="off">
      <Label>{label}</Label>
      {long ? (
        <TextArea rows={3} placeholder={placeholder} />
      ) : (
        <Input className={mono ? "mono" : ""} placeholder={placeholder} />
      )}
      {hint && (
        <Text slot="description" className="hint">
          {hint}
        </Text>
      )}
      <FieldError />
    </TextField>
  );
}

type ChoiceProps<T extends string> = {
  label: string;
  value: T;
  options: readonly { id: T; label: string }[];
  onChange: (value: T) => void;
  hideLabel?: boolean;
};

export function Choice<T extends string>({ label, value, options, onChange, hideLabel }: ChoiceProps<T>) {
  return (
    <Select
      className="field"
      selectedKey={value}
      onSelectionChange={(key) => onChange(key as T)}
      aria-label={hideLabel ? label : undefined}
    >
      {!hideLabel && <Label>{label}</Label>}
      <Button className="choice">
        <SelectValue />
        <Icon name="down" />
      </Button>
      <Popover className="popover">
        <ListBox items={options} className="menu">
          {(option) => (
            <ListBoxItem id={option.id} textValue={option.label} className="menu-item">
              {option.label}
            </ListBoxItem>
          )}
        </ListBox>
      </Popover>
    </Select>
  );
}

export function Toggle({
  children,
  ...props
}: {
  children: ReactNode;
  isSelected: boolean;
  isDisabled?: boolean;
  onChange: (selected: boolean) => void;
}) {
  return (
    <Switch {...props} className="toggle">
      <span className="track" />
      {children}
    </Switch>
  );
}

/** A window in front of the app. Escape, or a click outside, closes it. */
export function Sheet({
  title,
  onClose,
  children,
}: {
  title: string;
  onClose: () => void;
  children: ReactNode;
}) {
  return (
    <ModalOverlay className="overlay" isOpen onOpenChange={(open) => !open && onClose()} isDismissable>
      <Modal className="sheet">
        <Dialog>
          <Heading slot="title">{title}</Heading>
          {children}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

export function Problem({ children }: { children: ReactNode }) {
  return children ? (
    <p role="alert" className="problem">
      {children}
    </p>
  ) : null;
}

export function Empty({ title, children }: { title: string; children: ReactNode }) {
  return (
    <div className="empty">
      <h2>{title}</h2>
      <p>{children}</p>
    </div>
  );
}

type ScreenHeaderProps = {
  title: ReactNode;
  /** On a phone, the way back to the list that this was opened from. */
  back?: { label: string; onPress: () => void };
  children?: ReactNode;
};

/** The bar on top of a screen. The window is dragged by it. */
export function ScreenHeader({ title, back, children }: ScreenHeaderProps) {
  return (
    <header className="screen-header" data-tauri-drag-region>
      {back && <IconAction icon="previous" {...back} />}
      <h1 data-tauri-drag-region>{title}</h1>
      <div className="screen-actions">{children}</div>
    </header>
  );
}

/** Color never stands alone: a badge always says its state in words. */
export function Badge({
  tone,
  children,
}: {
  tone: "ok" | "warn" | "bad" | "idle" | "live";
  children: ReactNode;
}) {
  return <span className={`badge ${tone}`}>{children}</span>;
}
