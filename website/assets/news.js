/* Read-only public feed. Post text is never interpreted as markup. */
(function () {
  "use strict";
  const $ = id => document.getElementById("news-" + id);
  const api = "/api/news/v1/posts";
  const title = document.title;
  const lang = document.documentElement.lang;
  const kinds = new Map([
    ["article", T("Article")], ["video", T("Video")],
    ["short", T("Short video")], ["announcement", T("Announcement")]
  ]);
  const dates = new Intl.DateTimeFormat(lang, {day: "numeric", month: "short", year: "numeric"});
  const posts = new Map();
  // Keep the localized release available even if the community feed is offline.
  // String slugs cannot collide with the API's numeric IDs or affect its cursor.
  const release = $("mac");
  const mac = release && {
    id: release.dataset.post, kind: "announcement", source: "Genoryn", url: "",
    published_at: Date.parse(release.querySelector("time").dateTime) / 1000,
    title: release.querySelector("h2").textContent,
    summary: release.querySelector(".news-summary").textContent,
    body: Array.from(release.querySelectorAll("p:not(.news-summary)"), p => p.textContent).join("\n\n")
  };
  if (mac) posts.set(mac.id, mac);
  // A local article has its own translated URL. Keep it in search and filters
  // when the API refreshes the grid, without mixing it into numeric pagination.
  const feature = $("agility");
  const agility = feature && {
    id: feature.dataset.post, kind: "article", source: "Genoryn", body: feature.querySelector(".news-read").textContent,
    published_at: Date.parse(feature.querySelector("time").dateTime) / 1000,
    title: feature.querySelector("h2").textContent,
    summary: feature.querySelector(".news-summary").textContent
  };
  if (agility) posts.set(agility.id, agility);
  let category = "all", cursor = null, hasMore = false;
  let request = null, error = "", previousCard = null, selected = null;

  function el(tag, cls, text) {
    const node = document.createElement(tag);
    node.className = cls;
    if (text) node.textContent = text;
    return node;
  }

  function icon(symbol) {
    const ns = "http://www.w3.org/2000/svg";
    const svg = document.createElementNS(ns, "svg");
    const use = document.createElementNS(ns, "use");
    svg.setAttribute("aria-hidden", "true");
    svg.setAttribute("class", "ni");
    use.setAttribute("href", "#" + symbol);
    svg.append(use);
    return svg;
  }

  function valid(post) {
    return post && Number.isSafeInteger(post.id) && post.id > 0 && kinds.has(post.kind) &&
      Number.isSafeInteger(post.published_at) && post.published_at > 0 && post.published_at <= 8640000000000 &&
      ["title", "summary", "body", "source", "url"].every(key => typeof post[key] === "string") &&
      post.title.trim().length > 0;
  }

  function external(raw) {
    if (!/^https:\/\//i.test(raw) || /[\s\\]/.test(raw)) return null;
    try {
      const url = new URL(raw);
      return url.protocol === "https:" && url.hostname && !url.username && !url.password ? url : null;
    } catch (_) { return null; }
  }

  function videoLink(post) {
    if (post.kind !== "video" && post.kind !== "short") return null;
    const url = external(post.url);
    if (!url) return null;
    const query = url.searchParams;
    let id;
    if (url.host === "youtu.be") id = url.pathname.slice(1);
    else if (["www.youtube.com", "youtube.com", "m.youtube.com", "www.youtube-nocookie.com"].includes(url.host)) {
      const path = /^\/(?:shorts|embed|live)\/([^/]+)\/?$/.exec(url.pathname);
      id = url.pathname === "/watch" ? query.get("v") : path && path[1];
    }
    if (!id || !/^[\w-]{11}$/.test(id)) return null;
    const offset = query.get("t") || query.get("start") || url.hash.slice(1).replace(/^t=/, "");
    const parts = /^(?:(\d{1,3})h)?(?:(\d{1,5})m)?(?:(\d{1,7})s?)?$/.exec(offset);
    const start = parts ? Number(parts[1] || 0) * 3600 + Number(parts[2] || 0) * 60 + Number(parts[3] || 0) : 0;
    return {id, start};
  }

  // Before a click the only YouTube request is a thumbnail with no referrer.
  // Restore the cover when navigating or starting another player, including in the hidden list.
  let stopPlayer = null;
  function preview(post, clip) {
    const screen = el("div", "news-screen");
    const play = el("button", "news-play");
    play.type = "button";
    play.setAttribute("aria-label", T("Play video") + " — " + post.title);
    const image = el("img", "");
    image.alt = "";
    image.crossOrigin = "anonymous";
    image.referrerPolicy = "no-referrer";
    image.loading = "lazy";
    const thumb = "https://i.ytimg.com/vi/" + clip.id + "/";
    image.addEventListener("error", () => {
      image.addEventListener("error", () => image.remove(), {once: true});
      image.src = thumb + "hqdefault.jpg";
    }, {once: true});
    image.src = thumb + "maxresdefault.jpg";
    play.append(image, el("span", "news-play-icon"));
    play.addEventListener("click", () => {
      if (stopPlayer) stopPlayer();
      const frame = el("iframe", "");
      frame.title = post.title;
      frame.referrerPolicy = "strict-origin-when-cross-origin";
      frame.allow = "autoplay; encrypted-media; picture-in-picture; fullscreen";
      frame.allowFullscreen = true;
      frame.src = "https://www.youtube-nocookie.com/embed/" + clip.id + "?autoplay=1&playsinline=1" +
        (clip.start ? "&start=" + clip.start : "") + "&rel=0";
      screen.replaceChildren(frame);
      frame.focus({preventScroll: true});
      stopPlayer = () => {
        screen.replaceChildren(play);
        stopPlayer = null;
      };
    });
    screen.append(play);
    return screen;
  }

  function sourceCover(post) {
    if (post === mac) return release.querySelector(".news-cover").cloneNode(true);
    if (typeof post.image_url !== "string") return null;
    const url = external(post.image_url);
    if (!url) return null;
    const wirePhoto = url.host === "pub-6c7bc4b7453240baa9859169ffb3a6b1.r2.dev" &&
      /^\/uploads\/[a-f0-9]{40}\.(?:png|jpe?g|webp)$/.test(url.pathname) && !url.search && !url.hash;
    const verified = url.host === "genoryn.io" && /^\/api\/news\/v1\/images\/[a-f0-9]{64}\.jpg$/.test(url.pathname) &&
      !url.search && !url.hash;
    if (!wirePhoto && !verified && !(url.host === "genoryn.io" && url.pathname.startsWith("/assets/")) &&
        !(url.host === "i.ytimg.com" && url.pathname.startsWith("/vi/"))) return null;
    const image = el("img", "news-illustration");
    image.alt = "";
    if (!wirePhoto) image.crossOrigin = "anonymous";
    image.referrerPolicy = "no-referrer";
    image.loading = "lazy";
    const screen = el("div", "news-screen news-cover");
    const platform = (post.kind === "video" || post.kind === "short") && external(post.url);
    if (platform) {
      const play = el("a", "news-play");
      play.href = platform.href;
      play.target = "_blank";
      play.rel = "noopener noreferrer";
      play.setAttribute("aria-label", T("Play video") + " — " + post.title + " (" + platform.host + ")");
      play.append(image, el("span", "news-play-icon"));
      screen.append(play);
    } else {
      screen.append(image);
    }
    image.addEventListener("error", () => {
      image.remove();
      if (!platform) {
        screen.classList.add("news-missing");
        screen.append(icon(post.kind === "article" ? "n-news" : "news-" + post.kind));
      }
    }, {once: true});
    image.src = url.href;
    return screen;
  }

  function meta(post) {
    const line = el("div", "news-meta");
    line.append(el("span", "news-badge", kinds.get(post.kind)));
    const url = external(post.url);
    const thirdParty = url && url.host !== "genoryn.io" && url.host !== "www.genoryn.io";
    if (thirdParty) line.append(el("span", "news-badge", T("External source")));
    if (post.source || thirdParty) line.append(el("bdi", "", post.source || url.host));
    const video = post.kind === "video" || post.kind === "short";
    const source = typeof post.source_date === "string" && /^\d{4}-\d{2}-\d{2}$/.test(post.source_date)
      ? new Date(post.source_date + "T00:00:00Z") : null;
    // A calendar date from the source must keep the same day in every time zone.
    const original = source && Number.isFinite(+source) && source.toISOString().slice(0, 10) === post.source_date;
    const date = original ? source : new Date(post.published_at * 1000);
    const time = el("time", "", original ? date.toLocaleDateString(lang, {dateStyle: "long", timeZone: "UTC"}) : dates.format(date));
    time.dateTime = original ? post.source_date : date.toISOString();
    if (!video && !original) line.append(time);
    else {
      const stamp = el("div", "news-video-date", original ? T("Originally published") : T("Posted on Genoryn"));
      stamp.append(time);
      line.append(stamp);
    }
    return line;
  }

  function card(post) {
    if (post === agility) return feature;
    const clip = videoLink(post);
    const cover = clip ? preview(post, clip) : sourceCover(post);
    const platform = cover && (post.kind === "video" || post.kind === "short") && external(post.url);
    const a = el("a", "news-card");
    a.href = "#post-" + post.id;
    a.addEventListener("click", () => { previousCard = a; });
    const copy = el("div", "news-copy");
    copy.append(meta(post), el("h2", "", post.title));
    const summary = post.summary.trim() || post.body.trim().split("\n")[0];
    if (summary) copy.append(el("p", post.summary.trim() ? "news-summary" : "", summary));
    const read = el("span", "news-read", T("Read more"));
    read.append(icon("n-arrow"));
    if (platform) {
      const entry = el("article", "news-card news-with-cover");
      const actions = el("div", "news-actions");
      a.className = "news-details";
      a.setAttribute("aria-label", T("Read more") + " — " + post.title);
      a.append(read);
      const link = el("a", "news-original", T("View original"));
      link.href = platform.href;
      link.target = "_blank";
      link.rel = "noopener noreferrer";
      link.append(icon("n-arrow"));
      actions.append(a, link);
      copy.append(actions);
      entry.append(cover, copy);
      return entry;
    }
    const art = cover || el("div", "news-art");
    if (cover) a.classList.add("news-with-cover");
    else art.append(icon(post.kind === "article" ? "n-news" : "news-" + post.kind));
    copy.append(read);
    a.append(art, copy);
    return a;
  }

  function article(post) {
    const heading = el("h1", "", post.title);
    heading.tabIndex = -1;
    document.title = post.title + " — " + title;
    const content = $("post");
    content.replaceChildren(meta(post), heading);
    const clip = videoLink(post);
    const cover = clip ? preview(post, clip) : sourceCover(post);
    if (cover) content.append(cover);
    // An automatic card excerpt already appears at the start of the full story.
    const intro = post.summary.replace(/…$/, "").replace(/\s+/g, " ").trim();
    if (intro && !post.body.replace(/\s+/g, " ").trimStart().startsWith(intro)) {
      content.append(el("p", "news-intro", post.summary));
    }
    if (post.kind === "short" && /^https:\/\/genoryn\.io\/assets\/gnr-news-[a-z0-9-]+\.mp4$/.test(post.url)) {
      const video = el("video", "news-player");
      video.controls = true;
      video.playsInline = true;
      video.preload = "metadata";
      video.setAttribute("aria-label", post.title);
      video.src = post.url;
      content.append(video);
    }
    const url = external(post.url);
    const watch = post.kind === "video" || (post.kind === "short" && !content.querySelector("video"));
    if (!watch && post.body) content.append(el("div", "news-text", post.body));
    if (post === mac) content.append(release.querySelector(".news-source").cloneNode(true));
    if (url) {
      const link = el("a", "btn btn-primary news-source");
      link.href = url.href;
      link.target = "_blank";
      link.rel = "noopener noreferrer";
      if (watch) link.append(icon("news-video"));
      link.append(el("span", "", T("View original")), el("bdi", "", url.host), icon("n-arrow"));
      content.append(link);
    }
    if (watch && post.body) content.append(el("div", "news-text", post.body));
    window.scrollTo(0, 0);
    heading.focus({preventScroll: true});
  }

  function status(message) {
    $("grid").setAttribute("aria-busy", String(!!request && !selected));
    $("post").setAttribute("aria-busy", String(!!request && !!selected));
    $("status").textContent = message;
    $("retry").hidden = !error;
    $("more").hidden = !!(selected || request || error || !hasMore);
  }

  function render() {
    if (selected) return;
    if (stopPlayer) stopPlayer();
    const query = $("query").value.trim().toLocaleLowerCase(lang);
    const matches = Array.from(posts.values()).sort((a, b) => b.published_at - a.published_at).filter(p =>
      (category === "all" || category === p.kind) &&
      (!query || [p.title, p.summary, p.source, p.body].some(s => s.toLocaleLowerCase(lang).includes(query))));
    $("reset").hidden = category === "all" && !$("query").value;
    $("grid").replaceChildren(...matches.map(card));
    let message = "";
    if (!matches.length) message = posts.size ? T("No matching posts") : T("No posts yet");
    status(error || (request ? T("Loading news…") : message));
  }

  function cancel() {
    if (request) request.abort();
    request = null;
    error = "";
  }

  async function load() {
    cancel();
    const controller = new AbortController();
    request = controller;
    const timer = setTimeout(() => controller.abort(), 15000);
    const path = selected ? "/" + selected : cursor ? "?before=" + cursor : "";
    status(T("Loading news…"));
    try {
      const res = await fetch(api + path, {
        credentials: "omit", mode: "same-origin", redirect: "error", cache: "no-store",
        headers: {Accept: "application/json"}, signal: controller.signal
      });
      if (!res.ok) throw new Error();
      const data = await res.json();
      if (request !== controller) return;
      if (selected) {
        if (!valid(data.post) || data.post.id !== selected) throw new Error();
        article(data.post);
      } else {
        const page = data.posts;
        if (!Array.isArray(page) || page.length > 100 || typeof data.has_more !== "boolean" ||
            (data.has_more && !page.length) ||
            !page.every(p => valid(p) && (!cursor || p.id < cursor))) throw new Error();
        for (const p of page) posts.set(p.id, p);
        cursor = page.length ? Math.min(...page.map(p => p.id)) : 0;
        hasMore = data.has_more;
      }
    } catch (_) {
      if (request === controller) error = T("Could not load news.");
    } finally {
      clearTimeout(timer);
      if (request === controller) {
        request = null;
        if (selected) status(error);
        else render();
      }
    }
  }

  function route() {
    cancel();
    if (stopPlayer) stopPlayer();
    const match = /^#post-([1-9]\d*)$/.exec(location.hash);
    selected = match && Number.isSafeInteger(Number(match[1])) ? Number(match[1]) : null;
    if (mac && location.hash === "#post-" + mac.id) selected = mac.id;
    for (const link of document.querySelectorAll("a[data-lang]")) link.hash = selected ? "post-" + selected : "";
    $("list").hidden = !!selected;
    $("detail").hidden = !selected;
    const player = $("post").querySelector("video");
    if (player) player.pause();
    $("post").replaceChildren();
    document.title = title;
    status("");
    if (selected) {
      if (posts.has(selected)) article(posts.get(selected));
      else load();
    } else if (cursor === null) {
      render();
      load();
    } else {
      if (previousCard && previousCard.isConnected) previousCard.focus();
      else render();
      previousCard = null;
    }
  }

  function filter(kind) {
    category = kind;
    for (const btn of $("kinds").children) btn.setAttribute("aria-pressed", String(btn.dataset.kind === category));
    render();
  }
  $("kinds").addEventListener("click", e => {
    const btn = e.target.closest("button");
    if (btn) filter(btn.dataset.kind);
  });
  $("query").addEventListener("input", render);
  $("reset").addEventListener("click", () => {
    $("query").value = "";
    filter("all");
    $("query").focus();
  });
  $("more").addEventListener("click", load);
  $("retry").addEventListener("click", load);
  window.addEventListener("hashchange", route);
  route();
})();
