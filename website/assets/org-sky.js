// A decorative field of light. Only resize redraws the particles. All motion
// uses CSS, and the entire directory works without canvas or scripting.
(() => {
  "use strict";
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
  const wheel = document.querySelector(".org-wheel");
  const canvas = hero.querySelector("canvas");
  const ctx = canvas.getContext("2d");
  if (!ctx) return;

  function paint() {
    const { width, height, top } = hero.getBoundingClientRect();
    if (!width || !height) return;
    const scale = Math.min(2, devicePixelRatio || 1, 2700 / width, 1600 / height);
    canvas.width = Math.round(width * scale);
    canvas.height = Math.round(height * scale);
    ctx.setTransform(scale, 0, 0, scale, 0, 0);
    const frame = wheel.getBoundingClientRect();
    const mid = frame.top - top + frame.height / 2;
    const span = frame.height;
    const small = width <= 760;
    let seed = 314159;
    const random = () => (seed = Math.imul(1664525, seed) + 1013904223 >>> 0) / 4294967296;
    function glow(x,y,radius,strength) {
      const g = ctx.createRadialGradient(x,y,0,x,y,radius);
      g.addColorStop(0, "rgba(255,255,255," + strength + ")");
      g.addColorStop(0.28,"rgba(255,255,255," + strength * 0.35 + ")");
      g.addColorStop(1,"rgba(255,255,255,0)");
      ctx.fillStyle = g;
      ctx.fillRect(x-radius,y-radius,radius*2,radius*2);
    }
    ctx.globalCompositeOperation = "lighter";
    // Keep the heading, navigation and footer in quiet space.
    const amount = Math.min(3100, Math.floor(width * span / 295));
    for (let i=0; i<amount; ++i) {
      const x = random() * width, z = random()*2 - 1;
      const y = mid + z * span * .83;
      const size = .4 + 1.4 * Math.pow(random(),5);
      const a = (.2 + random() * .64) * (1 - z*z);
      if (size>1.66 && random()>.58) glow(x,y,7,a * .55);
      ctx.fillStyle = "rgba(255,255,255," + a + ")";
      ctx.fillRect(x,y,size,size);
    }
    // Depth rows are projected through a sinusoidal surface. One front per
    // side breaks up the symmetry of the navigation above it.
    const columns = Math.min(210,Math.floor(width / (small ? 4 : 8)));
    const rows = small ? 38 : 64;
    for (const side of [-1,1]) {
      ctx.save();
      ctx.translate(width/2,mid);
      ctx.scale(side,1);
      const half = width/2;
      const phase = side === 1 ? 0.84 : -0.18;
      const level = (u,v) => {
        const a = u * 5.7 + phase;
        return span * u * (.24 * Math.sin(a + v * 1.32) + .065 * Math.sin(2.2*a - v)
          + v * (.5 + .16 * Math.cos(1.22 * a - v)) + .065);
      };
      for (let layer=0;layer<rows;layer++) {
        const v = layer / (rows-1);
        const intensity = Math.pow(1-v,.84);
        const thickness = .64 + 1.05 * v;
        ctx.fillStyle = "rgba(255,255,255," + (.50 * intensity + .05) + ")";
        for (let j=1;j<=columns;j++) {
          const u = Math.pow((j + .22*v)/columns,1.36);
          if (u < .08) continue;
          const x = u * half, y = level(u,v);
          const size = thickness * (.75 + u * .6);
          ctx.fillRect(x,y,size,size);
          if (v < .4 && random()<.13) ctx.fillRect(x,y+(random()-.5)*32,size*.9,size*.9);
        }
      }
      for (let line=0;line<32;line++) {
        const v = -.04 - line*.016;
        ctx.beginPath();
        for (let j=0;j<=180;j++) {
          const u = j / 180;
          ctx.lineTo(half*u,level(u,v));
        }
        ctx.strokeStyle = "rgba(255,255,255," + ((1-line/32) * (line%8===0 ? .45 : .115)) + ")";
        ctx.lineWidth = line%8===0 ? .8 : .52;
        ctx.stroke();
      }
      for (let step=0;step<72;step++) {
        const u=step/71;
        glow(u*half,level(u,-.05),span*.15,.025);
      }
      ctx.restore();
    }
  }
  let frame;
  const invalidate = () => {
    cancelAnimationFrame(frame);
    frame = requestAnimationFrame(paint);
  };
  if ("ResizeObserver" in window) {
    const observer = new ResizeObserver(invalidate);
    observer.observe(hero);
    observer.observe(wheel);
  } else {
    window.addEventListener("resize",invalidate);
  }
  if ("IntersectionObserver" in window) {
    new IntersectionObserver(([entry]) => hero.classList.toggle("paused",!entry.isIntersecting)).observe(hero);
  }
  invalidate();
})();
