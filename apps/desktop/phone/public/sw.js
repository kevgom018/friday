// So that Friday opens on the phone even when the computer can't be reached, and can say so. It keeps
// the page itself, which is empty until it's connected, and nothing that Friday says.

const SHELL = "shell";
/** Then the page that's kept is shown instead. */
const PATIENCE_MS = 4000;

self.addEventListener("install", (event) => {
  event.waitUntil(
    fetch("/", { cache: "no-store" })
      .then(keep)
      .then(() => self.skipWaiting()),
  );
});
self.addEventListener("activate", (event) => event.waitUntil(self.clients.claim()));

self.addEventListener("fetch", (event) => {
  const { request } = event;
  if (request.method !== "GET" || new URL(request.url).origin !== self.location.origin) return;
  if (request.mode === "navigate") event.respondWith(page(event));
  else if (new URL(request.url).pathname.startsWith("/assets/")) event.respondWith(asset(request));
});

/** The computer's page if it answers, because it belongs to the Friday that runs there now. */
async function page(event) {
  const kept = await caches.match("/");
  try {
    const signal = kept ? AbortSignal.timeout(PATIENCE_MS) : undefined;
    const fresh = await fetch("/", { cache: "no-store", signal });
    if (!fresh.ok) return kept ?? fresh;
    event.waitUntil(keep(fresh.clone()));
    return fresh;
  } catch (problem) {
    if (kept) return kept;
    throw problem;
  }
}

/** Their names change with their contents, so one that's kept is always right. */
async function asset(request) {
  const kept = await caches.match(request);
  if (kept) return kept;
  const fresh = await fetch(request);
  if (fresh.ok) {
    const shell = await caches.open(SHELL);
    await shell.put(request, fresh.clone());
  }
  return fresh;
}

/** Puts a page and what it needs in the place of the last one. The page goes last, so that what's kept
 * always works. */
async function keep(fresh) {
  if (!fresh.ok) return;
  const html = await fresh.clone().text();
  const before = await caches.match("/");
  if (before && (await before.text()) === html) return;
  const shell = await caches.open(SHELL);
  const old = await shell.keys();
  const needs = html.match(/\/assets\/[\w.-]+/g) ?? [];
  await shell.addAll(needs);
  await shell.put("/", fresh);
  const isNeeded = ({ url }) => ["/", ...needs].includes(new URL(url).pathname);
  await Promise.all(old.filter((request) => !isNeeded(request)).map((request) => shell.delete(request)));
}
