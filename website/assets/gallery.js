(() => {
  "use strict";
  const view = document.getElementById("desktop-gallery");
  if (!view) return;
  const links = Array.from(view.querySelectorAll("nav a"));
  const full = view.querySelector(".gallery-shot");
  const img = full.querySelector("img");
  const counter = view.querySelector(".gallery-index");
  function show(n, focus) {
    const link = links[n];
    for (const other of links) other.removeAttribute("aria-current");
    link.setAttribute("aria-current", "true");
    counter.textContent = String(n + 1).padStart(2, "0") + " / " + links.length;
    full.href = link.href;
    img.alt = link.textContent;
    img.src = link.href;
    if (focus) link.focus({preventScroll:true});
    link.scrollIntoView({block:"nearest", inline:"nearest"});
  }
  links.forEach((link,n) => {
    link.addEventListener("click", e => {
      if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
      e.preventDefault();
      show(n, false);
    });
    link.addEventListener("keydown", e => {
      const keys = {ArrowLeft:(n + links.length - 1) % links.length,ArrowRight:(n + 1) % links.length,Home:0,End:links.length - 1};
      if (Object.hasOwn(keys,e.key)) {
        e.preventDefault(); show(keys[e.key],true);
      }
    });
  });
})();

// One in-page viewer for desktop, phone and extension previews. Never
// navigate away from a selected installer or discard the current fragment.
document.addEventListener("DOMContentLoaded", () => {
  const dialog = document.getElementById("shot-viewer");
  if (!dialog) return;
  document.body.append(dialog);
  const viewport = dialog.querySelector(".shot-viewport");
  const picture = viewport.querySelector("img");
  const caption = dialog.querySelector(".shot-caption");
  const steps = dialog.querySelector(".shot-steps");
  const counter = steps.querySelector("span");
  const [before, after] = steps.querySelectorAll("button");
  const close = dialog.querySelector(".shot-close");
  const zoom = dialog.querySelector(".shot-zoom");
  const inLabel = zoom.getAttribute("aria-label"), outLabel = zoom.title;
  let trigger, items, current, start;

  function resize(large) {
    dialog.classList.toggle("shot-enlarged", large);
    zoom.title = large ? outLabel : inLabel;
    zoom.setAttribute("aria-label", zoom.title);
    viewport.scrollTo(0, 0);
    if (large) viewport.scrollLeft = (viewport.scrollWidth - viewport.clientWidth) / 2;
  }
  function render(n) {
    current = (n + items.length) % items.length;
    const link = items[current];
    const thumb = link.querySelector("img");
    const name = thumb?.alt || link.querySelector("strong, span:not(:empty)")?.textContent?.trim() || link.textContent.trim();
    picture.alt = name;
    picture.src = thumb?.currentSrc || thumb?.src || link.href;
    picture.classList.toggle("shot-tall", thumb ? thumb.height > thumb.width : false);
    caption.textContent = name;
    counter.textContent = (current + 1) + " / " + items.length;
    steps.hidden = items.length < 2;
    resize(false);
  }
  function dismiss() {
    if (dialog.close) dialog.close();
    else { dialog.removeAttribute("open"); reset(); }
  }
  function reset() {
    document.documentElement.classList.remove("viewing-shot");
    picture.removeAttribute("src");
    trigger?.focus({preventScroll: true});
  }
  for (const gallery of document.querySelectorAll(".installer-media, .desktop-gallery, .apps-gallery, .capture-tiles")) {
    const tabs = Array.from(gallery.querySelectorAll("nav a"));
    const previews = Array.from(gallery.querySelectorAll("a")).filter(a => a.querySelector("img"));
    for (const link of previews) {
      link.removeAttribute("target");
      link.setAttribute("aria-haspopup", "dialog");
      link.setAttribute("aria-controls", dialog.id);
      link.addEventListener("click", event => {
        event.preventDefault();
        trigger = link;
        items = tabs.length ? tabs : previews;
        render(tabs.length ? Math.max(0, tabs.findIndex(t => t.hasAttribute("aria-current"))) : items.indexOf(link));
        document.documentElement.classList.add("viewing-shot");
        if (dialog.showModal) dialog.showModal();
        else dialog.setAttribute("open", "");
        close.focus({preventScroll:true});
      });
    }
  }
  before.onclick = () => render(current - 1);
  after.onclick = () => render(current + 1);
  zoom.onclick = () => resize(!dialog.classList.contains("shot-enlarged"));
  picture.onclick = () => zoom.click();
  close.onclick = dismiss;
  dialog.addEventListener("close", reset);
  dialog.addEventListener("click", e => { if (e.target === dialog || e.target === viewport) dismiss(); });
  dialog.addEventListener("keydown", e => {
    if (e.key === "Escape") { e.preventDefault(); dismiss(); return; }
    if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
    if (dialog.classList.contains("shot-enlarged")) return;
    e.preventDefault();
    render(current + (e.key === "ArrowLeft" ? -1 : 1));
  });
  viewport.addEventListener("touchstart", e => { start = e.touches.length === 1 ? e.touches[0] : null; }, {passive:true});
  viewport.addEventListener("touchend", e => {
    if (!start || items.length < 2 || dialog.classList.contains("shot-enlarged")) return;
    const dx = e.changedTouches[0].clientX - start.clientX;
    const dy = e.changedTouches[0].clientY - start.clientY;
    if (Math.abs(dx) > Math.max(48, Math.abs(dy) * 1.35)) {
      e.preventDefault();
      render(current + (dx < 0 ? 1 : -1));
    }
    start = null;
  }, {passive:false});
});
