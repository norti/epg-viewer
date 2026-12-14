if (/Android/i.test(navigator.userAgent || "")) {
  document.documentElement.classList.add("platform-android");
  document.body.classList.add("platform-android");
} else {
  const mobileCss = document.querySelector('link[href="styles/mobile.css"]');
  if (mobileCss) mobileCss.disabled = true;
}
