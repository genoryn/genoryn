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
