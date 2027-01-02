// Page appearance and app preview are independent so visitors can compare
// both screenshots without changing their reading environment.
const appearance = document.querySelector(".appearance");
function updateAppearance(mode) {
  applyAppearance(mode);
  for (const button of appearance.children) {
    button.setAttribute(
      "aria-pressed",
      String(button.dataset.mode === document.documentElement.dataset.appearance),
    );
  }
}

for (const button of appearance.children) {
  button.addEventListener("click", () => {
    const mode = button.dataset.mode;
    updateAppearance(mode);
    try {
      if (mode === "system") localStorage.removeItem(themeKey);
      else localStorage.setItem(themeKey, mode);
    } catch {
      // The change still applies to this tab.
    }
  });
}
systemTheme.addEventListener("change", () => {
  if (document.documentElement.dataset.appearance === "system") updateAppearance("system");
});
window.addEventListener("storage", (event) => {
  if (event.key === themeKey || event.key === null) updateAppearance(event.newValue);
});
updateAppearance(initialMode);
appearance.hidden = false;

// Contours behind the desktop preview.
const waves = document.getElementById("waves");
for (let i = 0; i <= 52; i++) {
  const t = i / 52;
  const line = document.createElementNS(waves.namespaceURI, "path");
  line.setAttribute(
    "d",
    [
      "M-100",
      186 + t * 340,
      "C105",
      170 + t * 540,
      132 + 94 * t,
      584 - t * 308,
      514,
      502 - t * 14,
      "M1540",
      112 + t * 407,
      "C1330",
      160 + t * 279,
      1320 - t * 70,
      540 - t * 320,
      940,
      490 + t * 38,
    ].join(" "),
  );
  line.setAttribute("stroke-opacity", (0.13 + 0.45 * Math.pow(Math.cos(t * 5), 4)).toFixed(3));
  waves.append(line);
}

const themes = document.querySelector(".themes");
const screenLink = document.querySelector(".screen");
for (const button of themes.children) {
  button.addEventListener("click", () => {
    const url = "media/analysis-" + button.dataset.theme + ".png" + screenLink.search;
    screenLink.href = url;
    screenLink.setAttribute(
      "aria-label",
      "Open the full-size RustCapX Analysis screenshot in " + button.textContent.trim(),
    );
    screenLink.querySelector("img").src = url;
    for (const other of themes.children) {
      other.setAttribute("aria-pressed", String(button === other));
    }
  });
}
themes.hidden = false;

// Same synthetic Harbor baseline as example() in rust/src/desktop/records.rs.
// Timestamp each interval at its end. The first frame defines the time origin.
function harborFrames() {
  const frames = [];
  let time = 0;
  let noise = 271828;
  for (let i = 0; i < 16000; i++) {
    noise = (Math.imul(noise, 1664525) + 1013904223) >>> 0;
    const change = (time >= 17 && time < 27) || time > 44 ? 0.95 : 0;
    const spike = i % 1421 === 380 ? 26 : i % 536 === 65 ? 4.1 : 0;
    const ms =
      7.6 +
      change +
      1.05 *
        ((noise / 4294967295 - 0.5) * 1.65 + Math.sin(time * 1.5) * 0.55 + Math.sin(time * 0.41) * 0.53) +
      spike;
    if (i) time += ms / 1000;
    if (time >= 60) break;
    frames.push({ time, ms });
  }
  return frames;
}

function initExample() {
  const frames = harborFrames();
  const spikes = frames.filter((f) => f.ms > 30);
  const plot = document.querySelector(".plot");
  const pin = document.getElementById("pin");
  const picker = document.querySelector(".picker");

  // 60 seconds and 40 ms map to the 600 by 200 SVG viewBox.
  const points = frames.map((f) => (f.time * 10).toFixed(2) + " " + (200 - f.ms * 5).toFixed(2));
  document.getElementById("curve").setAttribute("d", "M" + points.join("L"));
  let current;

  function select(index) {
    current = (index + spikes.length) % spikes.length;
    const { time, ms } = spikes[current];
    const x = time * 10;
    const y = 200 - ms * 5;
    document.getElementById("selected").setAttribute("d", "M" + x + " 200V" + y);
    pin.style.left = x / 6 + "%";
    pin.style.top = y / 2 + "%";
    document.getElementById("interval").textContent = ms.toFixed(2) + " ms";
    document.getElementById("when").textContent = "at " + time.toFixed(2) + " s";
    document.getElementById("position").textContent = current + 1 + " / " + spikes.length;
  }

  picker.firstElementChild.addEventListener("click", () => select(current - 1));
  picker.lastElementChild.addEventListener("click", () => select(current + 1));
  plot.addEventListener("click", (event) => {
    const bounds = plot.getBoundingClientRect();
    const target = ((event.clientX - bounds.left) / bounds.width) * 60;
    const distances = spikes.map((frame) => Math.abs(frame.time - target));
    select(distances.indexOf(Math.min(...distances)));
  });
  const durations = spikes.map((frame) => frame.ms);
  select(durations.indexOf(Math.max(...durations)));
  document.querySelector(".example").hidden = false;
}
initExample();
