// Runs before any test module loads. ProseMirror, prosemirror-keymap and
// TipTap read `navigator.platform` at import time to decide what `Mod` means
// and whether the Mac keymap applies; the desktop app is Mac-first.
Object.defineProperty(window.navigator, "platform", {
  value: "MacIntel",
  configurable: true,
});
