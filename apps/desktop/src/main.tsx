import "@fontsource-variable/inter";
import "@fontsource-variable/jetbrains-mono";
import "./styles.css";

import { QueryClientProvider } from "@tanstack/react-query";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { showSavedAppearance } from "./state/appearance";
import { FridayProvider } from "./state/friday";
import { createQueries } from "./state/queries";
import { host, transport } from "./tauri";

showSavedAppearance();

const root = document.getElementById("root");
if (!root) throw new Error("index.html has no #root");
createRoot(root).render(
  <StrictMode>
    <QueryClientProvider client={createQueries()}>
      <FridayProvider transport={transport} host={host}>
        <App />
      </FridayProvider>
    </QueryClientProvider>
  </StrictMode>,
);
