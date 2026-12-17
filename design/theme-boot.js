// Sets the colour mode before first paint: the saved choice, else the OS setting.
(function () {
  var saved = null;
  try { saved = localStorage.getItem("kuvert-theme"); } catch (e) { /* storage blocked */ }
  var dark = saved ? saved === "dark" : window.matchMedia("(prefers-color-scheme: dark)").matches;
  document.documentElement.classList.toggle("dark", dark);
})();
