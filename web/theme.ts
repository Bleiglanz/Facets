// Runs synchronously in <head>: applies the stored theme and sidebar state before the
// first paint, so there is no flash.
(() => {
  const root = document.documentElement;
  try {
    const theme = localStorage.getItem("facets.theme");
    if (theme === "light" || theme === "dark") root.dataset.theme = theme;
    if (localStorage.getItem("facets.sidebar") === "collapsed") root.classList.add("sidebar-collapsed");
  } catch {
    /* storage unavailable */
  }
})();
