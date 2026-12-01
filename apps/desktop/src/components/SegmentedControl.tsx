import { handleRadioGroupKeyDown } from "./radioGroupKeyboard";

export interface SegmentedOption<T extends string> {
  id: T;
  label: string;
}

interface SegmentedControlProps<T extends string> {
  label: string;
  options: readonly SegmentedOption<T>[];
  value: T;
  disabled?: boolean;
  onChange: (value: T) => void;
}

/**
 * Shared accessible segmented radio control consuming semantic color tokens.
 * Supports keyboard Left/Right navigation and preserves non-color active cues.
 */
export default function SegmentedControl<T extends string>({
  label,
  options,
  value,
  disabled = false,
  onChange,
}: SegmentedControlProps<T>) {
  const hasSelection = options.some((option) => option.id === value);

  return (
    <div className="ui-segmented" role="radiogroup" aria-label={label}>
      {options.map((option, index) => {
        const selected = option.id === value;
        return (
          <button
            key={option.id}
            type="button"
            role="radio"
            aria-checked={selected}
            tabIndex={selected || (!hasSelection && index === 0) ? 0 : -1}
            disabled={disabled}
            className={`ui-segmented-option ${selected ? "ui-segmented-option--active" : ""}`}
            onClick={() => onChange(option.id)}
            onKeyDown={disabled ? undefined : (event) => handleRadioGroupKeyDown(event, index, options, onChange)}
          >
            {option.label}
          </button>
        );
      })}
    </div>
  );
}
