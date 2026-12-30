import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

// Tests about days and hours need a fixed place; this one has no daylight saving time.
if (process.env.VITEST) process.env.TZ = "America/Puerto_Rico";

export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  // Tauri expects this exact port (src-tauri/tauri.conf.json).
  server: { port: 5183, strictPort: true, watch: { ignored: ["**/src-tauri/**"] } },
  build: { target: "safari16", chunkSizeWarningLimit: 1200 },
  test: { environment: "jsdom", setupFiles: ["src/test/setup.ts"], testTimeout: 15_000 },
});
