import { Check } from "lucide-react";
import type { AppearanceMode, AppearancePaletteId, AppearanceSettings, ResolvedTheme } from "../appSettingsTypes";
import { APPEARANCE_MODES, APPEARANCE_PALETTE_OPTIONS } from "../theme";
import SegmentedControl from "./SegmentedControl";
import Toggle from "./Toggle";
import { handleRadioGroupKeyDown } from "./radioGroupKeyboard";

interface AppearanceSettingsSectionProps {
  appearance: AppearanceSettings;
  resolvedTheme: ResolvedTheme;
  saveStatus: string | null;
  onChange: (next: AppearanceSettings) => void;
}

export default function AppearanceSettingsSection({
  appearance,
  resolvedTheme,
  saveStatus,
  onChange,
}: AppearanceSettingsSectionProps) {
  function handleModeChange(mode: AppearanceMode) {
    if (mode === appearance.mode) return;
    onChange({ ...appearance, mode });
  }

  function handlePaletteChange(palette: AppearancePaletteId) {
    if (palette === appearance.palette) return;
    onChange({ ...appearance, palette });
  }

  return (
    <div className="settings-section appearance-settings">
      <h3>Appearance</h3>
      <p className="settings-section-copy">
        Choose Light, Dark, or System mode and pick a color palette. Layout, typography, and controls stay consistent across presets. Changes preview and save immediately.
      </p>

      <div className="appearance-group">
        <div className="appearance-group-label">Mode</div>
        <SegmentedControl
          label="Appearance mode"
          options={APPEARANCE_MODES}
          value={appearance.mode}
          onChange={handleModeChange}
        />
        {appearance.mode === "system" && (
          <p className="appearance-hint">
            Following your operating system appearance (currently {resolvedTheme === "light" ? "Light" : "Dark"}).
          </p>
        )}
      </div>

      <div className="appearance-group">
        <div className="appearance-group-label">Color palette</div>
        <div className="appearance-palette-grid" role="radiogroup" aria-label="Color palette">
          {APPEARANCE_PALETTE_OPTIONS.map((option, index) => {
            const selected = option.id === appearance.palette;
            const swatch = option.swatches[resolvedTheme];
            return (
              <button
                key={option.id}
                type="button"
                role="radio"
                aria-checked={selected}
                tabIndex={selected ? 0 : -1}
                data-palette-option={option.id}
                className={`appearance-palette-card ${selected ? "appearance-palette-card--active" : ""}`}
                onClick={() => handlePaletteChange(option.id)}
                onKeyDown={(event) => handleRadioGroupKeyDown(event, index, APPEARANCE_PALETTE_OPTIONS, handlePaletteChange)}
              >
                <span className="appearance-swatch-bar" aria-hidden="true" style={{ background: swatch.surface }}>
                  <span className="appearance-swatch-panel" style={{ background: swatch.panel }}>
                    <span className="appearance-swatch-dot" style={{ background: swatch.accent }} />
                    <span className="appearance-swatch-dot" style={{ background: swatch.ok }} />
                    <span className="appearance-swatch-dot" style={{ background: swatch.warn }} />
                  </span>
                </span>
                <span className="appearance-palette-meta">
                  <span className="appearance-palette-name">
                    {option.label}
                    {selected && <Check size={14} className="appearance-palette-check" aria-hidden="true" />}
                  </span>
                  <span className="appearance-palette-description">{option.description}</span>
                </span>
              </button>
            );
          })}
        </div>
      </div>

      <div className="appearance-group">
        <div className="appearance-group-label">Terminal</div>
        <Toggle
          checked={appearance.terminalFollowsLightMode}
          onChange={() => onChange({ ...appearance, terminalFollowsLightMode: !appearance.terminalFollowsLightMode })}
          label="Match terminal to Light mode"
        />
        <p className="appearance-hint">
          Terminals always follow your selected palette&apos;s dark theme. Turn this on to switch terminals to the palette&apos;s light theme in Light mode (some coding tools keep their own dark colors).
        </p>
      </div>

      {saveStatus && (
        <div
          role={saveStatus === "Appearance settings could not be saved." ? "alert" : "status"}
          className={`retention-status ${saveStatus === "Saved" ? "retention-status--ok" : ""}`}
        >
          {saveStatus}
        </div>
      )}
    </div>
  );
}
