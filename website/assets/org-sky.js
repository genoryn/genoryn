// The animated service diagram only reflects a focused or hovered link.
// Every destination can be opened directly, even if motion is disabled.
(() => {
  "use strict";
  // Match the translated routes in seo.local_url. Talks handles its own
  // session redirects, so its paths and language selection stay intact.
  const prefix = document.documentElement.dataset.pathPrefix;
  if (prefix) {
    const portals = new Map([
      ["genoryn.org", "/hub"], ["genoryn.app", "/apps"], ["genoryn.net", "/seed"],
      ["genoryn.live", "/live"], ["genoryn.community", "/community"],
      ["genoryn.exchange", "/exchange"], ["genoryn.trade", "/swap"]
    ]);
    for (const a of document.querySelectorAll('a[href^="https://genoryn."]')) {
      if (a.hostname === "genoryn.io" && !a.pathname.startsWith("/talks/")) {
        a.pathname = prefix + a.pathname;
      } else if (portals.has(a.hostname) && a.pathname === "/") {
        a.pathname = prefix + portals.get(a.hostname);
      }
    }
  }
  const shortcuts = document.querySelector(".org-menu");
  const language = document.querySelector(".nav-lang-btn");
  function closeMenu() {
    shortcuts.setAttribute("aria-expanded","false");
  }
  shortcuts.addEventListener("click", () => {
    const open = shortcuts.getAttribute("aria-expanded") !== "true";
    shortcuts.setAttribute("aria-expanded",String(open));
    language.setAttribute("aria-expanded","false");
  });
  document.addEventListener("click", e => {
    if (!shortcuts.contains(e.target)) closeMenu();
  });
  document.addEventListener("focusin", e => {
    if (!e.target.closest(".org-menu, .org-shortcuts")) closeMenu();
    if (!e.target.closest(".nav-lang")) language.setAttribute("aria-expanded","false");
  });
  document.addEventListener("keydown", e => {
    if (e.key === "Escape" && shortcuts.getAttribute("aria-expanded") === "true") {
      closeMenu();
      shortcuts.focus();
    }
  });
  const hero = document.querySelector(".hero");
  const icon = hero.querySelector(".org-glyph use");
  const routes = [...hero.querySelectorAll("[data-glyph]")];
  function render() {
    const target = routes.find(a => a === document.activeElement)
      || (matchMedia("(hover: hover)").matches && routes.find(a => a.matches(":hover")));
    if (target) icon.setAttribute("href", "#" + target.dataset.glyph);
    hero.classList.toggle("org-highlight", !!target);
  }
  for (const route of routes) {
    for (const type of ["pointerenter","pointerleave","focus","blur"]) {
      route.addEventListener(type, () => requestAnimationFrame(render));
    }
  }
  if ("IntersectionObserver" in window) {
    new IntersectionObserver(([entry]) => hero.classList.toggle("paused",!entry.isIntersecting)).observe(hero);
  }
})();
