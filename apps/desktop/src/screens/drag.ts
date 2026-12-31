// Dragging a planned block in the week view, with a mouse or a finger. It works out where the block
// would go; whether it may go there is up to Friday.

import { type PointerEvent as ReactPointerEvent, type RefObject, useEffect, useRef, useState } from "react";
import type { Block } from "../protocol";
import { dragged, type Part, type Span, timeAt } from "./week";

/** Less than this is a click. */
const SLACK_PX = 5;
/** A finger that moves sooner scrolls. */
const HOLD_MS = 350;
/** This close to the edge, the hours scroll. */
const EDGE_PX = 48;

export type Moving = Span & { block: Block };

/** The time under the pointer: the columns are the days, and their height is 24 hours. */
function timeUnder(grid: HTMLElement, days: Date[], x: number, y: number): Date | undefined {
  const columns = [...grid.querySelectorAll<HTMLElement>(".day-hours")];
  const rects = columns.map((column) => column.getBoundingClientRect());
  const found = rects.findIndex((rect) => x < rect.right);
  const index = found < 0 ? rects.length - 1 : found;
  const [day, rect] = [days[index], rects[index]];
  return day && rect && timeAt(day, (y - rect.top) / rect.height);
}

/** `drop` gets the block's new time. While it runs, the block stays where it was dropped. */
export function useBlockDrag(
  grid: RefObject<HTMLElement | null>,
  days: Date[],
  drop: (block: Block, to: Span) => Promise<unknown>,
) {
  const [moving, setMoving] = useState<Moving>();
  const wasDragged = useRef(false);
  const stop = useRef<() => void>(undefined);
  // Leaving the screen ends it.
  useEffect(() => () => stop.current?.(), []);

  const begin = (event: ReactPointerEvent, block: Block, part: Part) => {
    if (event.button !== 0 || stop.current || moving || !grid.current) return;
    const hours = grid.current;
    const from = timeUnder(hours, days, event.clientX, event.clientY);
    if (!from) return;
    const { pointerId } = event;
    const isTouch = event.pointerType === "touch";
    const at = { x: event.clientX, y: event.clientY };
    const began = { ...at };
    let to: Span | undefined;
    let isDragging = false;
    let scrolling = 0;

    const follow = () => {
      const time = timeUnder(hours, days, at.x, at.y);
      if (!time) return;
      const next = dragged(block, part, from, time);
      if (to && +next.start === +to.start && +next.end === +to.end) return;
      to = next;
      setMoving({ block, ...next });
    };
    const scroll = () => {
      const { top, bottom } = hours.getBoundingClientRect();
      const head = hours.querySelector(".day > header")?.getBoundingClientRect().height ?? 0;
      const by = at.y < top + head + EDGE_PX ? -8 : at.y > bottom - EDGE_PX ? 8 : 0;
      if (by) {
        hours.scrollTop += by;
        follow();
      }
      scrolling = requestAnimationFrame(scroll);
    };
    const start = () => {
      isDragging = true;
      wasDragged.current = true;
      follow();
      scrolling = requestAnimationFrame(scroll);
    };
    const hold = isTouch ? window.setTimeout(start, HOLD_MS) : 0;

    const move = (event: PointerEvent) => {
      if (event.pointerId !== pointerId) return;
      at.x = event.clientX;
      at.y = event.clientY;
      if (isDragging) return follow();
      if (Math.hypot(at.x - began.x, at.y - began.y) < SLACK_PX) return;
      if (isTouch) end();
      else start();
    };
    const release = async (event: PointerEvent) => {
      if (event.pointerId !== pointerId) return;
      const isSame = !to || (+to.start === Date.parse(block.start) && +to.end === Date.parse(block.end));
      end();
      if (isDragging && to && !isSame) await drop(block, to);
      setMoving(undefined);
    };
    const cancel = () => {
      end();
      setMoving(undefined);
    };
    const key = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || !isDragging) return;
      event.stopPropagation();
      cancel();
    };
    // Without this, a finger would scroll the page under the block.
    const touch = (event: TouchEvent) => {
      if (isDragging && event.cancelable) event.preventDefault();
    };
    const end = () => {
      stop.current = undefined;
      window.clearTimeout(hold);
      cancelAnimationFrame(scrolling);
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", release);
      window.removeEventListener("pointercancel", cancel);
      window.removeEventListener("keydown", key, true);
      window.removeEventListener("touchmove", touch);
      // Letting go also counts as a click on the block, a moment later.
      window.setTimeout(() => {
        wasDragged.current = false;
      }, 100);
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", release);
    window.addEventListener("pointercancel", cancel);
    window.addEventListener("keydown", key, true);
    window.addEventListener("touchmove", touch, { passive: false });
    stop.current = end;
  };

  return { moving, begin, wasDragged };
}
