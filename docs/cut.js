const find = (selector) => document.querySelector(selector);
const film = find("video");
const timeline = find(".timeline");
const play = find("#play");
const mute = find("#mute");
const scrub = find(".tracks input");
const fps = 60;
const format = (n) => String(n).padStart(2, "0");
function drawRuler() {
  const ruler = find(".ruler");
  ruler.replaceChildren();
  const step = Math.ceil(film.duration / 10);
  for (let second = 0; second < film.duration; second += step) {
    const tick = document.createElement("span");
    tick.textContent = "00:" + format(second);
    tick.style.left = (second / film.duration) * 100 + "%";
    ruler.append(tick);
  }
}
let raf;
function paint() {
  const frame = Math.min(
    +scrub.max,
    Math.floor(film.currentTime * fps + 0.0001),
  );
  const time =
    "00:00:" + format(Math.floor(frame / 60)) + ":" + format(frame % 60);
  find("#time").textContent = time;
  scrub.value = String(frame);
  scrub.setAttribute("aria-valuetext", time);
  timeline.style.setProperty("--pos", (frame / +scrub.max) * 100 + "%");
}
function loop() {
  paint();
  if (!film.paused) raf = requestAnimationFrame(loop);
}
function state() {
  cancelAnimationFrame(raf);
  play.setAttribute("aria-label", film.paused ? "Play" : "Pause");
  play
    .querySelector("path")
    .setAttribute(
      "d",
      film.paused ? "M6 3l15 9-15 9Z" : "M5 3h5v18H5zm9 0h5v18h-5z",
    );
  loop();
}
function toggle() {
  if (film.paused)
    film.play().catch(() => {
      film.controls = true;
    });
  else film.pause();
}
function seek(frame) {
  film.pause();
  film.currentTime = Math.max(0, Math.min(+scrub.max, frame)) / fps;
  paint();
}
function ready() {
  drawRuler();
  scrub.max = String(Math.round(film.duration * fps) - 1);
  film.controls = false;
  timeline.hidden = find(".transport").hidden = false;
  state();
}
film.addEventListener("loadedmetadata", ready);
if (film.readyState >= 1) ready();
film.addEventListener("play", state);
film.addEventListener("pause", state);
film.addEventListener("seeked", paint);
film.addEventListener("ended", state);
play.onclick = film.onclick = toggle;
scrub.oninput = () => seek(+scrub.value);
find("#back").onclick = () => seek(+scrub.value - 1);
find("#next").onclick = () => seek(+scrub.value + 1);
mute.onclick = () => {
  film.muted = !film.muted;
};
film.onvolumechange = () => {
  mute.setAttribute("aria-label", film.muted ? "Unmute" : "Mute");
  mute
    .querySelector("use")
    .setAttribute("href", film.muted ? "#silent" : "#sound");
};
const expand = find("#expand");
if (document.fullscreenEnabled || film.webkitEnterFullscreen) {
  expand.hidden = false;
  expand.onclick = () => {
    if (document.fullscreenEnabled) film.requestFullscreen();
    else film.webkitEnterFullscreen();
  };
  film.onfullscreenchange = () => {
    film.controls = !!document.fullscreenElement;
    film.onclick = film.controls ? null : toggle;
  };
}
document.addEventListener("keydown", (e) => {
  if (
    e.target.closest("button,a,summary") ||
    e.metaKey ||
    e.ctrlKey ||
    e.altKey ||
    timeline.getBoundingClientRect().bottom < 0
  )
    return;
  if (e.code === "Space") {
    e.preventDefault();
    toggle();
  }
  if (e.target !== scrub && ["ArrowRight", "ArrowLeft"].includes(e.code)) {
    e.preventDefault();
    seek(+scrub.value + (e.code === "ArrowRight" ? 1 : -1));
  }
});
const descriptions = [
  "Trim across tracks, switch multicam angles and cut by transcript.",
  "Match shots with color wheels, hue curves, masks and scopes.",
  "Balance tracks, automate levels and route audio to buses.",
];
find(".tools").hidden = false;
const buttons = document.querySelectorAll(".tools button");
const shot = find("#workspace");
buttons.forEach(
  (button, index) =>
    (button.onclick = () => {
      buttons.forEach((other) =>
        other.setAttribute("aria-pressed", String(other === button)),
      );
      shot.src = "media/" + button.dataset.frame;
      shot.alt = button.textContent + " workspace";
      find("figcaption").textContent = descriptions[index];
      if (!matchMedia("(prefers-reduced-motion: reduce)").matches)
        shot.animate(
          [{ clipPath: "inset(0 100% 0 0)" }, { clipPath: "inset(0)" }],
          { duration: 420, easing: "cubic-bezier(.15,.83,.3,1)" },
        );
    }),
);
