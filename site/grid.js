// Lets the fixed background grid drift at a fifth of the scroll speed.
// The offset wraps at one cell, so the pattern stays continuous.
(() => {
  if (matchMedia("(prefers-reduced-motion: reduce)").matches) return;
  const root = document.documentElement;
  let queued = false;
  const update = () => {
    queued = false;
    const cell = parseFloat(getComputedStyle(root).getPropertyValue("--cell")) || 240;
    root.style.setProperty("--drift", ((scrollY * 0.2) % cell).toFixed(1));
  };
  addEventListener("scroll", () => {
    if (!queued) { queued = true; requestAnimationFrame(update); }
  }, { passive: true });
  addEventListener("resize", update);
  update();
})();
