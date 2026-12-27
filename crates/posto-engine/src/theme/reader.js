// Says what a stylesheet's variables come down to, in light and in dark.
// Runs in a page of its own, where reader.rs calls it.
globalThis.readTheme = (base, css, keys) => {
  const sheet = (text) => {
    const style = document.createElement("style");
    style.textContent = text;
    document.head.append(style);
  };
  sheet(base);
  sheet(css);
  // Whatever way a color is written, a canvas has it in numbers.
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = 1;
  const pixel = canvas.getContext("2d", { willReadFrequently: true });
  const hex = (color) => {
    pixel.clearRect(0, 0, 1, 1);
    pixel.fillStyle = color;
    pixel.fillRect(0, 0, 1, 1);
    const [r, g, b, a] = pixel.getImageData(0, 0, 1, 1).data;
    return "#" + [r, g, b, a].map((part) => part.toString(16).padStart(2, "0")).join("");
  };
  // A variable that isn't set, or isn't a color, leaves what's inherited.
  const NONE = "rgb(1, 2, 3)";
  const around = document.createElement("div");
  const probe = document.createElement("div");
  around.style.setProperty("color", NONE, "important");
  around.append(probe);
  document.body.append(around);
  const read = (mode) => {
    document.documentElement.className = "";
    document.body.className = `theme-${mode}`;
    const colors = {};
    for (const key of keys) {
      probe.style.setProperty("color", `var(--${key})`, "important");
      const color = getComputedStyle(probe).color;
      if (color !== NONE) colors[key] = hex(color);
    }
    return colors;
  };
  window.ipc.postMessage(JSON.stringify({ light: read("light"), dark: read("dark") }));
};
