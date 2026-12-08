// Points the header's Download button at the visitor's platform.
// Without JavaScript it links to the download section.
(() => {
  const button = document.getElementById("download");
  if (!button) return;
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
    label = "macOS — planned";
    icon = "apple";
  }
  button.textContent = icon === "apple" ? label : `${label} ↓`;
  button.href = href;
  if (icon) {
    const img = document.createElement("img");
    img.src = `icons/${icon}.svg`;
    img.alt = "";
    button.prepend(img);
  }
})();
