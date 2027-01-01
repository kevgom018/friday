// What keeps the top of the app in its place on an iPhone. How iOS draws it can only be seen there.

import { readFileSync } from "node:fs";
import { afterEach, expect, test, vi } from "vitest";
import { fitKeyboard } from "./viewport";

const page = document.documentElement;

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

test("the keyboard is noticed, also when iOS makes the window smaller with it", () => {
  const visible = Object.assign(new EventTarget(), { height: 812, scale: 1 });
  vi.stubGlobal("visualViewport", visible);
  vi.stubGlobal("innerHeight", 812);
  vi.stubGlobal("scrollTo", vi.fn());
  vi.spyOn(page, "clientHeight", "get").mockReturnValue(812);
  const become = (height: number) => {
    visible.height = height;
    vi.stubGlobal("innerHeight", height);
    visible.dispatchEvent(new Event("resize"));
  };
  fitKeyboard();
  expect(page.hasAttribute("data-keyboard")).toBe(false);
  become(416);
  expect(page.hasAttribute("data-keyboard")).toBe(true);
  expect(page.style.getPropertyValue("--height")).toBe("416px");
  become(812);
  expect(page.hasAttribute("data-keyboard")).toBe(false);
});

test("the strip that keeps iOS from blurring the top is right before the app, and only on the phone", () => {
  const body = (file: string) => {
    const html = readFileSync(file, "utf8");
    return new DOMParser().parseFromString(html, "text/html").body;
  };
  // The styles that pin the app count on that place.
  expect(body("phone/index.html").querySelector(".top-edge + #root")).not.toBeNull();
  expect(body("index.html").querySelector(".top-edge")).toBeNull();
});
