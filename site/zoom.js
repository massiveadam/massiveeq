// Tap a screenshot to see it full size; tap again or press Escape to close.
(() => {
  const shots = document.querySelectorAll(".frame img");
  if (!shots.length || !window.HTMLDialogElement) return;
  const dialog = document.createElement("dialog");
  dialog.className = "zoom";
  const full = document.createElement("img");
  full.alt = "";
  dialog.append(full);
  document.body.append(dialog);
  dialog.addEventListener("click", () => dialog.close());
  dialog.addEventListener("close", () => full.removeAttribute("src"));
  for (const shot of shots) {
    shot.tabIndex = 0;
    shot.setAttribute("role", "button");
    shot.setAttribute("aria-label", `View larger: ${shot.alt}`);
    const open = () => {
      full.src = shot.currentSrc || shot.src;
      full.alt = shot.alt;
      dialog.classList.toggle("tall", shot.naturalHeight > shot.naturalWidth);
      dialog.showModal();
    };
    shot.addEventListener("click", open);
    shot.addEventListener("keydown", (e) => {
      if (e.key === "Enter" || e.key === " ") { e.preventDefault(); open(); }
    });
  }
})();
