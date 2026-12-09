// The hero recording: still for people who prefer reduced motion, and
// paused while it is off screen.
(() => {
  const video = document.querySelector(".hero-video");
  if (!video) return;
  const still = window.matchMedia("(prefers-reduced-motion: reduce)");
  let visible = true;
  const update = () => {
    if (still.matches || !visible || document.hidden) {
      video.pause();
      if (still.matches) video.currentTime = 0;
    } else {
      video.play().catch(() => {});
    }
  };
  if (still.matches) video.removeAttribute("autoplay");
  still.addEventListener("change", update);
  document.addEventListener("visibilitychange", update);
  if ("IntersectionObserver" in window) {
    new IntersectionObserver(([entry]) => {
      visible = entry.isIntersecting;
      update();
    }).observe(video);
  }
  update();
})();
