import { cleanup } from "@testing-library/react";
import { afterEach } from "vitest";

// React needs to know that it's being tested, so that updates finish before a check.
(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

// jsdom has no layout; React Aria asks for these.
Element.prototype.scrollIntoView ??= () => {};
globalThis.ResizeObserver ??= class {
  observe() {}
  unobserve() {}
  disconnect() {}
};

afterEach(() => {
  cleanup();
  localStorage.clear();
  window.location.hash = "";
  // `startOnPhone` pretends to have one.
  Reflect.deleteProperty(window, "matchMedia");
});
