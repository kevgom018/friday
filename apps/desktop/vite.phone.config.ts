// The web app for a paired phone. fridayd has its files inside (crates/fridayd/build.rs), so this has to
// be built before fridayd is.

import react from "@vitejs/plugin-react";
import { defineConfig, type Plugin } from "vite";

/** Nothing of the desktop app's bridge may end up on a phone. */
const withoutTauri: Plugin = {
  name: "without-tauri",
  generateBundle() {
    const found = [...this.getModuleIds()].filter((id) => /@tauri-apps|src\/tauri\.ts/.test(id));
    if (found.length > 0) this.error(`the phone's app must not have Tauri in it: ${found.join(", ")}`);
  },
};

export default defineConfig({
  root: "phone",
  plugins: [react(), withoutTauri],
  build: {
    outDir: "../../../crates/fridayd/web/app",
    emptyOutDir: true,
    target: "safari18",
    chunkSizeWarningLimit: 1200,
    // Whole files only: the content policy allows no `data:` addresses for fonts.
    assetsInlineLimit: 0,
    modulePreload: false,
  },
});
