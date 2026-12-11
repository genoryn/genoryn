/* A page that moved: go to its new address, keeping what follows # (an offer link, a section). */
(function () {
  var s = document.currentScript, to = s && s.getAttribute("data-to");
  if (to && /^\/(?!\/)[a-z0-9\/-]*$/.test(to)) location.replace(to + location.search + location.hash);
})();
