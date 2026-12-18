/** Editor key bindings (§6 Command system / Undo-redo). "Mod" is Cmd on macOS and Ctrl elsewhere. */
export const keymap = {
  bold: "Mod+b",
  italic: "Mod+i",
  code: "Mod+e",
  strike: "Mod+Shift+x",
  link: "Mod+k",
  undo: "Mod+z",
  redo: "Mod+Shift+z",
  redoAlt: "Mod+y",
  duplicate: "Mod+d",
  moveUp: "Mod+Shift+ArrowUp",
  moveDown: "Mod+Shift+ArrowDown",
  search: "Mod+k"
} as const;

export const isMac = () => typeof navigator !== "undefined" && /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent);

export interface KeyLike {
  key: string;
  metaKey: boolean;
  ctrlKey: boolean;
  shiftKey: boolean;
  altKey: boolean;
}

/** Matches an event against a binding such as "Mod+Shift+z". */
export const matchKey = (event: KeyLike, binding: string, mac = isMac()): boolean => {
  const parts = binding.split("+");
  const key = parts.pop()!;
  const wantMod = parts.includes("Mod");
  const wantShift = parts.includes("Shift");
  const wantAlt = parts.includes("Alt");
  const mod = mac ? event.metaKey : event.ctrlKey;
  if (wantMod !== mod) return false;
  if (wantShift !== event.shiftKey) return false;
  if (wantAlt !== event.altKey) return false;
  return event.key.toLowerCase() === key.toLowerCase();
};

export const shortcutLabel = (binding: string, mac = isMac()) =>
  binding
    .replace("Mod", mac ? "⌘" : "Ctrl")
    .replace("Shift", mac ? "⇧" : "Shift")
    .replace("ArrowUp", "↑")
    .replace("ArrowDown", "↓")
    .replace(/\+/g, mac ? "" : "+")
    .replace(/([a-z])$/, (c) => c.toUpperCase());
