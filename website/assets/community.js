/* Public reading only. No forum cookies, external embeds, account lookups or private APIs. */
(function () {
  "use strict";
  const $ = id => document.getElementById(id);
  const home = "https://genoryn.io";
  const local = path => home + GKI18N.path(path);
  document.querySelectorAll('a[href^="https://genoryn.io/"]').forEach(link => {
    const url = new URL(link.href);
    if (url.pathname.startsWith("/talks/")) return;
    link.href = local(url.pathname) + url.search + url.hash;
  });
  $("theme").addEventListener("click", () => window.fxToggleTheme());
  const menu = document.querySelector(".nav-lang");
  if (menu) {
    const button = menu.querySelector("button");
    const update = open => {
      button.setAttribute("aria-expanded", String(open));
      menu.classList.toggle("open", open);
    };
    button.addEventListener("click", () => update(!menu.classList.contains("open")));
    document.addEventListener("click", event => { if (!menu.contains(event.target)) update(false); });
    document.addEventListener("focusin", event => { if (!menu.contains(event.target)) update(false); });
    document.addEventListener("keydown", event => {
      if (event.key === "Escape" && menu.classList.contains("open")) { update(false); button.focus(); }
    });
  }

  const labels = new Map([
    ["article", T("Article")], ["announcement", T("Announcement")],
    ["video", T("Video")], ["short", T("Short video")]
  ]);
  const dates = new Intl.DateTimeFormat(document.documentElement.lang, {
    day: "numeric", month: "short", year: "numeric"
  });
  const filters = document.querySelector(".filter");
  const controls = filters.querySelectorAll("button");
  const list = $("stories");
  const node = (tag, cls, value) => {
    const child = document.createElement(tag);
    if (cls) child.className = cls;
    if (value) child.textContent = value;
    return child;
  };
  const group = p => p.kind === "short" ? "video" : p.kind;
  function valid(p) {
    return p && labels.has(p.kind) && Number.isSafeInteger(p.id) && p.id > 0 &&
      Number.isSafeInteger(p.published_at) && p.published_at > 0 && p.published_at <= 8640000000000 &&
      ["url", "title", "source", "summary"].every(k => typeof p[k] === "string") && p.title.trim();
  }
  function videoCover(link) {
    try {
      const u = new URL(link);
      if (u.protocol !== "https:" || u.username || u.password || u.port) return "";
      const path = /^\/(?:shorts|embed|live)\/([\w-]{11})\/?$/.exec(u.pathname);
      let id;
      if (u.host === "youtu.be") id = u.pathname.slice(1);
      if (["youtube.com", "m.youtube.com", "www.youtube.com", "www.youtube-nocookie.com"].includes(u.host)) {
        id = u.pathname === "/watch" ? u.searchParams.get("v") : path && path[1];
      }
      return id && /^[\w-]{11}$/.test(id) ? "https://i.ytimg.com/vi/" + id + "/hqdefault.jpg" : "";
    } catch (_) { return ""; }
  }
  function cover(p) {
    const video = group(p) === "video";
    const media = node("span", "cover");
    const icon = document.createElementNS("http://www.w3.org/2000/svg", "svg");
    const use = document.createElementNS(icon.namespaceURI, "use");
    use.setAttribute("href", video ? "#cm-video" : "#cm-story");
    icon.append(use);
    media.setAttribute("aria-hidden", "true");
    media.append(icon);
    // Only approved image paths, never an arbitrary third-party tracking URL.
    const raw = typeof p.image_url === "string" ? p.image_url : "";
    let src = video ? videoCover(p.url) : "";
    if (/^https:\/\/genoryn\.io\/api\/news\/v1\/images\/[a-f0-9]{64}\.jpg$/.test(raw)) {
      src = new URL(raw).pathname;
    } else if (/^https:\/\/genoryn\.io\/assets\/[a-zA-Z0-9_-]+\.(jpg|jpeg|png|webp)$/.test(raw)) {
      src = new URL(raw).pathname;
    } else if (/^https:\/\/i\.ytimg\.com\/vi\/[a-zA-Z0-9_-]{11}\/(hqdefault|maxresdefault|mqdefault|default)\.jpg$/.test(raw)) {
      src = raw;
    } else if (/^https:\/\/pub-6c7bc4b7453240baa9859169ffb3a6b1\.r2\.dev\/uploads\/[a-f0-9]{40}\.(png|jpe?g|webp)$/.test(raw)) {
      src = raw;
    }
    if (!src) src = "/assets/agility-cover.webp";
    {
      const img = node("img");
      img.alt = "";
      img.loading = "lazy";
      img.referrerPolicy = "no-referrer";
      img.decoding = "async";
      img.addEventListener("load", () => media.classList.add("illustrated"));
      img.addEventListener("error", () => {
        const backup = video && videoCover(p.url);
        if (img.src.endsWith("/assets/agility-cover.webp")) { img.remove(); return; }
        if (backup && img.src !== backup) img.src = backup;
        else img.src = "/assets/agility-cover.webp";
      });
      img.src = src;
      media.prepend(img);
    }
    if (video) media.classList.add("clip");
    return media;
  }
  function story(p) {
    const card = node("a", "story");
    card.href = local("/news") + "#post-" + p.id;
    const copy = node("div", "copy");
    const meta = node("div", "meta");
    const time = node("time");
    const date = new Date(p.published_at * 1000);
    time.dateTime = date.toISOString();
    time.textContent = dates.format(date);
    meta.append(node("span", "category", labels.get(p.kind)), time);
    let source = "";
    try {
      const url = new URL(p.url);
      if (![home, "https://www.genoryn.io"].includes(url.origin)) source = url.host;
    } catch (_) { /* An internal announcement may have no source URL. */ }
    if (source) meta.append(node("span", "external", T("External source")));
    const title = node("h3", "", p.title.slice(0, 300));
    title.dir = "auto";
    copy.append(meta, title);
    if (p.summary) {
      const summary = node("p", "", p.summary.slice(0, 500));
      summary.dir = "auto";
      copy.append(summary);
    }
    if (p.source || source) copy.append(node("bdi", "credit", p.source.slice(0, 120) || source));
    card.append(cover(p), copy);
    return card;
  }
  let posts = [];
  function show(kind) {
    controls.forEach(button => button.setAttribute("aria-pressed", String(button.dataset.kind === kind)));
    const matches = posts.filter(p => kind === "all" || group(p) === kind);
    list.replaceChildren(...matches.slice(0, 6).map(story));
    $("notice").textContent = matches.length ? "" : T("No news yet.");
  }
  controls.forEach(button => button.addEventListener("click", () => show(button.dataset.kind)));

  async function load() {
    $("retry").hidden = true;
    $("notice").textContent = T("Loading news…");
    const request = new AbortController();
    const timer = setTimeout(() => request.abort(), 12000);
    try {
      const res = await fetch("/api/news/v1/posts", {
        credentials: "omit", mode: "same-origin", redirect: "error", cache: "no-store",
        headers: {Accept: "application/json"}, signal: request.signal
      });
      if (!res.ok) throw new Error();
      const data = await res.json();
      if (!Array.isArray(data.posts) || data.posts.length > 100) throw new Error();
      posts = data.posts.filter(valid).sort((a, b) => b.published_at - a.published_at || b.id - a.id);
      if (data.posts.length && !posts.length) throw new Error();
      const kinds = new Set(posts.map(group));
      filters.hidden = kinds.size < 2;
      controls.forEach(button => { button.hidden = button.dataset.kind !== "all" && !kinds.has(button.dataset.kind); });
      show("all");
    } catch (_) {
      $("notice").textContent = T("Could not load news.");
      $("retry").hidden = false;
    } finally { clearTimeout(timer); }
  }
  $("retry").addEventListener("click", load);
  load();
})();
