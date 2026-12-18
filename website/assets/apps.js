// Device detection is a local display hint only. Never construct a download URL from it.
// Run in the head so the correct platform is visible before the first paint.
(() => {
  "use strict";
  const root = document.documentElement;
  const platforms = ["windows", "macos", "linux", "android", "extension", "ios"];
  const fromHash = () => platforms.find(key => "#" + key === location.hash);
  const hint = navigator.userAgentData?.platform || "";
  const platform = navigator.platform || "";
  const ua = navigator.userAgent || "";
  const device = /android/i.test(hint + ua) ? "android"
    : /iPhone|iPad|iPod/i.test(hint + platform + ua) || (/Mac/i.test(platform) && navigator.maxTouchPoints > 1) ? "ios"
    : /CrOS/i.test(ua) || hint === "Chrome OS" ? "extension"
    : /Mac/i.test(hint + platform + ua) ? "macos"
    : /Windows|Win32|Win64/i.test(hint + platform + ua) ? "windows"
    : /Linux/i.test(hint + platform + ua) ? "linux"
    : /Mobile/i.test(ua) ? "android" : "windows";
  root.dataset.device = device;
  root.dataset.installer = fromHash() || device;

  document.addEventListener("DOMContentLoaded", () => {
    const list = document.querySelector(".installer-tabs");
    if (!list) { delete root.dataset.installer; return; }
    const links = Array.from(list.querySelectorAll("[data-choose]"));
    const panels = Array.from(document.querySelectorAll("[data-app]"));
    const preferred = links.find(link => link.dataset.choose === device);
    if (preferred) list.prepend(preferred);
    const dedicated = document.body.dataset.page === "apps";
    const galleries = dedicated ? installAppsNav() : null;

    function display(key) {
      const selected = panels.find(panel => panel.dataset.app === key) || panels[0];
      if (!selected) { delete root.dataset.installer; return; }
      root.dataset.installer = selected.dataset.app;
      for (const link of links) {
        if (link.dataset.choose === selected.dataset.app) link.setAttribute("aria-current", "true");
        else link.removeAttribute("aria-current");
      }
      galleries?.show(selected.dataset.app + "-gallery");
    }
    function navigate() {
      const target = document.getElementById(location.hash.slice(1));
      const explicit = fromHash();
      if (explicit || !location.hash) display(explicit || device);
      if (target?.matches(".installer-resources > details")) target.open = true;
      if (explicit && target) {
        const anchor = dedicated ? target.querySelector(".installer-copy") : target;
        anchor?.scrollIntoView({ block: "start", behavior: "instant" });
      }
      if (galleries?.has(target)) {
        galleries.show(target.id);
        galleries.top.scrollIntoView({ block: "start", behavior: "instant" });
      }
    }
    list.addEventListener("click", event => {
      const link = event.target.closest("a[data-choose]");
      if (!link || event.button || event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return;
      event.preventDefault();
      display(link.dataset.choose);
      history.replaceState(history.state, "", link.hash);
      if (dedicated) {
        // The mobile selector sits below the download. Bring a changed package
        // back into view without activating or modifying any release link.
        const copy = document.querySelector(".platform-deck [data-app='" + link.dataset.choose + "'] .installer-copy");
        if (!copy) return;
        const header = document.querySelector(".apps-header").getBoundingClientRect();
        const bounds = copy.querySelector(".installer-actions").getBoundingClientRect();
        if (bounds.top < header.bottom || bounds.bottom > window.innerHeight) {
          copy.scrollIntoView({ block: "start", behavior: "instant" });
        }
      }
    });
    document.querySelectorAll(".installer-check a[href='#verify']").forEach(link => {
      link.addEventListener("click", () => { document.getElementById("verify").open = true; });
    });
    display(fromHash() || device);
    navigate();
    window.addEventListener("hashchange", navigate);

    // Only genoryn.app has its own masthead and the expanded set of guides.
    // The download page continues to use the common website controls.
    function installAppsNav() {
      const language = document.querySelector(".apps-header .nav-lang");
      const button = language?.querySelector(".nav-lang-btn");
      const open = state => button?.setAttribute("aria-expanded", String(state));
      button?.addEventListener("click", () => open(button.getAttribute("aria-expanded") !== "true"));
      button?.addEventListener("keydown", e => {
        if (e.key === "ArrowDown") {
          e.preventDefault();
          open(true);
          language.querySelector("a[data-lang]")?.focus();
        }
      });
      language?.addEventListener("focusout", e => {
        if (!language.contains(e.relatedTarget)) open(false);
      });
      document.addEventListener("click", e => {
        if (!language?.contains(e.target)) open(false);
        const choice = e.target.closest(".apps-header a[data-lang]");
        if (choice) {
          try { localStorage.setItem("gk-lang", choice.dataset.lang); } catch {}
          choice.hash = location.hash;
        }
      });
      document.addEventListener("keydown", e => {
        if (e.key === "Escape" && button?.getAttribute("aria-expanded") === "true") {
          open(false);
          button.focus();
        }
      });
      document.getElementById("apps-theme").addEventListener("click", () => window.fxToggleTheme());
      document.querySelector('.apps-menu a[href="#verify"]').addEventListener("click", () => {
        document.getElementById("verify").open = true;
      });

      // Reuse the real installation instructions and platform artwork. Never
      // clone or rewrite release URLs, package names or checksums.
      for (const shortcut of document.querySelectorAll(".apps-choices [data-install]")) {
        const key = shortcut.dataset.install;
        const icon = links.find(link => link.dataset.choose === key)?.querySelector("svg");
        const panel = panels.find(item => item.dataset.app === key);
        const guide = panel?.querySelector(".installer-how");
        if (!guide) continue;
        if (icon) shortcut.prepend(icon.cloneNode(true));
        const heading = guide.querySelector("h3");
        const label = document.createElement("span");
        label.className = "eyebrow";
        label.textContent = panel.querySelector("h2").textContent;
        heading.before(label);
        heading.tabIndex = -1;
        shortcut.addEventListener("click", e => {
          if (e.button || e.ctrlKey || e.metaKey || e.shiftKey || e.altKey) return;
          e.preventDefault();
          display(key);
          history.replaceState(history.state, "", shortcut.hash);
          heading.focus({preventScroll: true});
          guide.scrollIntoView({block:"start"});
        });
      }
      // Match the desktop gallery's full-resolution links in the installer
      // panels. Leave the existing macOS link and default fallback intact.
      for (const image of document.querySelectorAll(".platform-deck .installer-media > div > img")) {
        const full = document.createElement("a");
        full.href = image.src;
        full.target = "_blank";
        full.rel = "noopener";
        image.replaceWith(full);
        full.append(image);
      }

      // The platform glyph also identifies the active package when the dial
      // is below the fold. Keep the localized heading and accessible name.
      for (const panel of panels) {
        const icon = links.find(link => link.dataset.choose === panel.dataset.app)?.querySelector("svg");
        if (icon) panel.querySelector("h2").prepend(icon.cloneNode(true));
      }
      const top = document.getElementById("screenshots");
      const groups = Array.from(top.querySelectorAll(":scope > section"));
      const tabs = Array.from(top.querySelectorAll(".apps-platforms a"));
      function show(id) {
        const active = groups.find(group => group.id === id) || groups[0];
        for (const group of groups) group.hidden = group !== active;
        for (const tab of tabs) {
          if (tab.hash === "#" + active.id) tab.setAttribute("aria-current", "true");
          else tab.removeAttribute("aria-current");
        }
      }
      for (const tab of tabs) tab.addEventListener("click", e => {
        if (e.button || e.ctrlKey || e.metaKey || e.shiftKey || e.altKey) return;
        e.preventDefault();
        show(tab.hash.slice(1));
        history.replaceState(history.state, "", tab.hash);
      });
      return {show, top, has: target => groups.includes(target)};
    }
  });
})();
