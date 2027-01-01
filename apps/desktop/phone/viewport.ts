// The keyboard of an iPhone covers the page instead of making it smaller, and then pushes all of it up.
// So the app is made as tall as what's still visible.

/** Smaller changes are the browser's own bars. */
const KEYBOARD_PX = 120;

export function fitKeyboard() {
  const visible = window.visualViewport;
  if (!visible) return;
  const page = document.documentElement;
  const adapt = () => {
    // Zoomed in, the visible part is small for another reason.
    if (visible.scale > 1.01) return;
    page.style.setProperty("--height", `${visible.height}px`);
    // Not `window.innerHeight`: with the app pinned to the top, iOS makes that smaller too.
    page.toggleAttribute("data-keyboard", page.clientHeight - visible.height > KEYBOARD_PX);
    window.scrollTo(0, 0);
  };
  visible.addEventListener("resize", adapt);
  visible.addEventListener("scroll", adapt);
  adapt();
}
