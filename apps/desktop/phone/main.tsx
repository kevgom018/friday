// The same app as on the computer, for a phone's browser: another Transport, and no Host.

import "@fontsource-variable/inter";
import "@fontsource-variable/jetbrains-mono";
import "../src/styles.css";

import { QueryClientProvider } from "@tanstack/react-query";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "../src/App";
import { showSavedAppearance } from "../src/state/appearance";
import { FridayProvider } from "../src/state/friday";
import { createQueries } from "../src/state/queries";
import { phone } from "./device";
import { SocketTransport } from "./socket";
import { fitKeyboard } from "./viewport";

void navigator.serviceWorker?.register("/sw.js").catch(() => {}); // only for when there's no connection
showSavedAppearance();
fitKeyboard();

const root = document.getElementById("root");
if (!root) throw new Error("index.html has no #root");
const transport = new SocketTransport();
createRoot(root).render(
  <StrictMode>
    <QueryClientProvider client={createQueries()}>
      <FridayProvider transport={transport} phone={phone}>
        <App />
      </FridayProvider>
    </QueryClientProvider>
  </StrictMode>,
);
