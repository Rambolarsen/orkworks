import type { KeyboardEvent } from "react";

export function handleRadioGroupKeyDown<T extends string>(
  event: KeyboardEvent<HTMLButtonElement>,
  index: number,
  options: readonly { id: T }[],
  onChange: (id: T) => void,
) {
  const count = options.length;
  if (count === 0) return;

  let nextIndex: number;
  switch (event.key) {
    case "ArrowRight":
    case "ArrowDown":
      nextIndex = (index + 1) % count;
      break;
    case "ArrowLeft":
    case "ArrowUp":
      nextIndex = (index - 1 + count) % count;
      break;
    case "Home":
      nextIndex = 0;
      break;
    case "End":
      nextIndex = count - 1;
      break;
    default:
      return;
  }

  event.preventDefault();
  const target = options[nextIndex];
  if (!target) return;
  onChange(target.id);
  const radios = event.currentTarget.parentElement?.querySelectorAll<HTMLButtonElement>('[role="radio"]');
  radios?.[nextIndex]?.focus();
}
