const modifierAliases = new Map([
  ["CmdOrCtrl", "CommandOrControl"],
  ["Cmd", "Command"],
  ["Ctrl", "Control"],
  ["Meta", "Super"],
]);

// Match macOS menus' Control, Option, Shift, Command order.
const macModifierSymbols = new Map([
  ["Control", "⌃"],
  ["Alt", "⌥"],
  ["AltGr", "AltGr"],
  ["Shift", "⇧"],
  ["Command", "⌘"],
]);
const textModifierOrder = ["Control", "Alt", "Option", "AltGr", "Shift", "Command", "Super"];
const modifierNames = new Set(["CommandOrControl", ...textModifierOrder]);

const keyLabels = new Map<string, [mac: string, text: string, spoken?: string]>([
  ["Up", ["↑", "Up", "Up Arrow"]],
  ["Down", ["↓", "Down", "Down Arrow"]],
  ["Left", ["←", "Left", "Left Arrow"]],
  ["Right", ["→", "Right", "Right Arrow"]],
  ["Home", ["↖", "Home"]],
  ["End", ["↘", "End"]],
  ["PageUp", ["⇞", "Page Up"]],
  ["PageDown", ["⇟", "Page Down"]],
  ["Return", ["↩", "Enter"]],
  ["Enter", ["↩", "Enter"]],
  ["Tab", ["⇥", "Tab"]],
  ["Esc", ["⎋", "Esc", "Escape"]],
  ["Escape", ["⎋", "Esc", "Escape"]],
  ["Backspace", ["⌫", "Backspace"]],
  ["Delete", ["⌦", "Delete"]],
  ["Plus", ["+", "Plus"]],
]);

export function formatHotkeyLabel(accelerator: string, platform: string | undefined): { visible: string; spoken: string } {
  const mac = platform === "darwin";
  const parts = accelerator.split("+").map((part) => part.trim()).map((part) => modifierAliases.get(part) ?? part);
  const keys = parts.filter((part) => !modifierNames.has(part));
  const [key] = keys;
  // A draft can be invalid until Save validates it. Keep that text inspectable.
  if (keys.length !== 1 || !key) return { visible: accelerator, spoken: accelerator };

  const modifiers = new Set(parts.filter((part) => modifierNames.has(part)).map((part) => {
    if (part === "CommandOrControl") return mac ? "Command" : "Control";
    if (mac && part === "Option") return "Alt";
    if (mac && part === "Super") return "Command";
    return part;
  }));
  // Electron's macOS menu takes an explicit Plus as the shifted character.
  if (mac && key === "Plus") modifiers.delete("Shift");
  const order = mac ? [...macModifierSymbols.keys()] : textModifierOrder;
  const ordered = order.filter((part) => modifiers.has(part));
  const spokenModifiers = ordered.map((part) => {
    if (mac && part === "Alt") return "Option";
    if (platform === "win32" && part === "Super") return "Windows";
    return part;
  });
  const [macKey, textKey, spokenKey = textKey] = keyLabels.get(key) ?? [key, key];
  const keyDescription = mac && textKey === "Enter" ? "Return" : spokenKey;
  const spoken = [...spokenModifiers, keyDescription].join(" plus ");

  if (mac && !modifiers.has("AltGr")) {
    return { visible: ordered.map((part) => macModifierSymbols.get(part)).join("") + macKey, spoken };
  }
  const textModifiers = spokenModifiers.map((part) => part === "Control" ? "Ctrl" : part === "Windows" ? "Win" : part);
  return { visible: [...textModifiers, textKey].join("+"), spoken };
}
