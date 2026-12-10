// Points every Download button (data-download) at the visitor's platform.
// Without JavaScript they link to the download section.
(() => {
  const buttons = document.querySelectorAll("[data-download]");
  if (!buttons.length) return;
  const ua = navigator.userAgent;
  const platform = (navigator.userAgentData && navigator.userAgentData.platform) || ua;
  const home = document.body.classList.contains("home") ? "" : "./";
  const apk = document.querySelector("#android a.button");
  let label = "Download", href = `${home}#get`, icon = null;
  if (/Android/i.test(ua)) {
    label = "Download for Android";
    href = apk ? apk.href : `${home}#android`;
    icon = "android";
  } else if (/CrOS/i.test(ua)) {
    // ChromeOS: point at both and let the visitor choose.
  } else if (/Linux/i.test(platform)) {
    label = "Download for Linux";
    href = `${home}#linux`;
    icon = "linux";
  } else if (/Mac/i.test(platform) && !/iPhone|iPad/i.test(ua)) {
    label = "Download for Mac";
    href = `${home}#macos`;
    icon = "apple";
  }
  for (const button of buttons) {
    button.textContent = `${label} ↓`;
    button.href = href;
    if (icon) {
      const img = document.createElement("img");
      img.src = `icons/${icon}.svg`;
      img.alt = "";
      button.prepend(img);
    }
  }
})();

// The release page remains useful during publishing or if the API is unavailable.
(() => {
  const download = document.querySelector("[data-macos-download]");
  if (!download) return;
  // The ZIP downloads in place, so explain the first launch while it does.
  const steps = document.getElementById("mac-first-launch");
  download.addEventListener("click", () => {
    if (steps && steps.showModal && download.href.endsWith(".zip")) {
      setTimeout(() => steps.showModal(), 0);
    }
  });
  fetch("https://api.github.com/repos/massiveadam/massiveeq/releases")
    .then(response => response.ok ? response.json() : null)
    .then(releases => {
      if (!Array.isArray(releases)) return;
      for (const release of releases) {
        const version = /^(?:macos-)?v(\d+\.\d+\.\d+)$/.exec(release.tag_name);
        if (!version || !Array.isArray(release.assets)) continue;
        const file = `MassiveEQ-macOS-${version[1]}.zip`;
        if (!release.assets.some(asset => asset.name === file && asset.state === "uploaded")) continue;
        download.href = `https://github.com/massiveadam/massiveeq/releases/download/${version[0]}/${file}`;
        download.textContent = "Download ZIP ↓";
        break;
      }
    })
    .catch(() => {});
})();
