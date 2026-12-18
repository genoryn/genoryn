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

    function display(key) {
      const selected = panels.find(panel => panel.dataset.app === key) || panels[0];
      if (!selected) { delete root.dataset.installer; return; }
      root.dataset.installer = selected.dataset.app;
      for (const link of links) {
        if (link.dataset.choose === selected.dataset.app) link.setAttribute("aria-current", "true");
        else link.removeAttribute("aria-current");
      }
    }
    function navigate() {
      const target = document.getElementById(location.hash.slice(1));
      const explicit = fromHash();
      if (explicit || !location.hash) display(explicit || device);
      if (target?.matches(".installer-resources > details")) target.open = true;
      if (explicit && target) target.scrollIntoView({ block: "start", behavior: "instant" });
    }
    list.addEventListener("click", event => {
      const link = event.target.closest("a[data-choose]");
      if (!link || event.button || event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return;
      event.preventDefault();
      display(link.dataset.choose);
      history.replaceState(history.state, "", link.hash);
    });
    document.querySelectorAll(".installer-check a[href='#verify']").forEach(link => {
      link.addEventListener("click", () => { document.getElementById("verify").open = true; });
    });
    display(fromHash() || device);
    navigate();
    window.addEventListener("hashchange", navigate);
  });
})();
