// What a tool was asked to do or gave back.

import { words } from "../format";
import type { JsonValue } from "../protocol";

const plain = (value: JsonValue) => (typeof value === "string" ? value : JSON.stringify(value, null, 2));

/** A tool's input as names and values, which is easier to check than JSON. */
export function ToolInput({ input }: { input: JsonValue }) {
  const isObject = typeof input === "object" && input !== null && !Array.isArray(input);
  const entries: [string, JsonValue][] = isObject
    ? Object.entries(input)
    : input === null
      ? []
      : [["input", input]];
  if (entries.length === 0) return <p className="hint">No details.</p>;
  return (
    <dl className="tool-input">
      {entries.map(([name, value]) => (
        <div key={name}>
          <dt>{words(name)}</dt>
          <dd>{plain(value)}</dd>
        </div>
      ))}
    </dl>
  );
}
