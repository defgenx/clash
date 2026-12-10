// The phone page's service worker (docs/remote.md → Notifications): it shows
// the notifications this clash sends and opens the page on a tap. It caches
// nothing and answers no request, so the page always comes from the Mac.
"use strict";

self.addEventListener("install", () => self.skipWaiting());
self.addEventListener("activate", (event) => event.waitUntil(self.clients.claim()));

/// Only a page address of this clash's own is opened.
function pageUrl(url) {
  return typeof url === "string" && url.startsWith("/remote/") ? url : "/remote/";
}

self.addEventListener("push", (event) => {
  let n = {};
  try {
    n = event.data ? event.data.json() : {};
  } catch (_) {}
  const text = (v) => (typeof v === "string" ? v : "");
  event.waitUntil(
    self.registration.showNotification(text(n.title) || "clash", {
      body: text(n.body),
      tag: text(n.tag) || undefined,
      icon: "icon.png",
      badge: "icon.png",
      data: { url: pageUrl(n.url) },
    })
  );
});

self.addEventListener("notificationclick", (event) => {
  event.notification.close();
  const url = new URL(pageUrl(event.notification.data && event.notification.data.url), self.location.origin).href;
  event.waitUntil(
    (async () => {
      const open = await self.clients.matchAll({ type: "window", includeUncontrolled: true });
      const page = open.find((w) => w.url.startsWith(`${self.location.origin}/remote`));
      if (page) {
        await page.focus();
        page.postMessage({ clashOpen: url });
        return;
      }
      await self.clients.openWindow(url);
    })()
  );
});
