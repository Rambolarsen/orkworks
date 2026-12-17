import { useEffect, useRef, useState } from "react";
import { ChevronRight, Copy, FileWarning, Package, Plus, RefreshCw } from "lucide-react";
import type {
  SkillEntry,
  SkillInventory,
  SkillPreview,
  SkillScope,
  SkillTool,
} from "../skillTypes";

const toolNames: Record<SkillTool, string> = {
  codex: "Codex",
  claude: "Claude Code",
  copilot: "GitHub Copilot CLI",
  opencode: "OpenCode",
};

const message = (error: unknown) =>
  error instanceof Error ? error.message : "Could not complete the request.";

type SkillDetailState = { id: string; text: string } | null;

function skillNameGroups(skills: readonly SkillEntry[]) {
  const groups = new Map<string, SkillEntry[]>();
  for (const skill of skills) {
    const sources = groups.get(skill.name) || [];
    sources.push(skill);
    groups.set(skill.name, sources);
  }
  return [...groups].sort(([a], [b]) => a.localeCompare(b));
}

function sourceOriginLabel(skill: SkillEntry): string {
  const joinedPlugins = skill.plugins?.join(" · ");
  if (joinedPlugins) return joinedPlugins;
  if (skill.management === "apm") {
    return `APM · ${skill.packageSource || "package unknown"}`;
  }
  if (skill.management === "plugin") return "Plugin (name unknown)";
  return "Local file · ownership unknown";
}

function integrityMessage(
  integrity: NonNullable<SkillEntry["apmIntegrity"]>,
): string {
  if (integrity.status === "differs") return "SKILL.md differs from APM record.";
  if (integrity.status === "matches") return "SKILL.md matches APM record.";
  return `SKILL.md comparison unavailable: ${integrity.reason || "No comparison result."}`;
}

function emptySkillsMessage(
  inventory: SkillInventory | null,
  changedOnly: boolean,
): string {
  if (!inventory) return "Loading skills…";
  if (changedOnly) return "No changed skills match the current filters.";
  return "No matching skills found in the inspected roots.";
}

function filterSkills(
  skills: readonly SkillEntry[],
  criteria: Readonly<{
    query: string;
    tool: string;
    filterScope: string;
    changedOnly: boolean;
  }>,
): SkillEntry[] {
  const needle = criteria.query.toLowerCase();
  return skills.filter((skill) => {
    if (criteria.filterScope && skill.scope !== criteria.filterScope) return false;
    if (criteria.changedOnly && skill.apmIntegrity?.status !== "differs") return false;
    if (criteria.tool && !skill.tools.includes(criteria.tool as SkillTool)) return false;
    const haystack = [
      skill.name,
      skill.description,
      skill.packageSource || "",
      ...(skill.plugins || []),
      ...skill.paths,
    ]
      .join(" ")
      .toLowerCase();
    return haystack.includes(needle);
  });
}

function partitionSkills(filtered: readonly SkillEntry[]) {
  const pluginEntries = new Map<string, SkillEntry[]>();
  const localSkills: SkillEntry[] = [];
  for (const skill of filtered) {
    const plugins = new Set(skill.plugins);
    if (plugins.size === 0 && skill.management === "plugin") {
      plugins.add("Plugin (name unknown)");
    }
    if (plugins.size === 0) localSkills.push(skill);
    for (const plugin of plugins) {
      const entries = pluginEntries.get(plugin) || [];
      entries.push(skill);
      pluginEntries.set(plugin, entries);
    }
  }
  return {
    pluginGroups: [...pluginEntries].sort(([a], [b]) => a.localeCompare(b)),
    localGroups: skillNameGroups(localSkills),
  };
}

function hasLocalAndPluginOverlap(sources: readonly SkillEntry[]): boolean {
  return sources.some(
    (local) =>
      local.management === "local" &&
      !local.plugins?.length &&
      sources.some(
        (plugin) =>
          (plugin.management === "plugin" || Boolean(plugin.plugins?.length)) &&
          plugin.resolvedPath !== local.resolvedPath,
      ),
  );
}

function findOverlappingNames(skills: readonly SkillEntry[]): Set<string> {
  return new Set(
    skillNameGroups(skills)
      .filter(([, sources]) => hasLocalAndPluginOverlap(sources))
      .map(([name]) => name),
  );
}

function keyedItems<T>(
  items: readonly T[],
  baseKey: (item: T) => string,
): Array<{ key: string; item: T }> {
  const counts = new Map<string, number>();
  return items.map((item) => {
    const base = baseKey(item);
    const seen = (counts.get(base) ?? 0) + 1;
    counts.set(base, seen);
    return { key: `${base}#${seen}`, item };
  });
}

function SkillSourceCard({
  name,
  skill,
  busy,
  detail,
  onReadDetail,
  onCloseDetail,
}: Readonly<{
  name: string;
  skill: SkillEntry;
  busy: boolean;
  detail: SkillDetailState;
  onReadDetail: (skillId: string) => void;
  onCloseDetail: () => void;
}>) {
  return (
    <section
      data-skill-source={skill.id}
      className="skills-source"
      aria-label={`${name} source: ${skill.paths[0]}`}
    >
      <h4>
        <span className="skills-badge">
          {skill.scope === "workspace" ? "Workspace" : "Personal"}
        </span>
        <span>{sourceOriginLabel(skill)}</span>
        {skill.plugins?.length && skill.management === "apm" ? (
          <span className="skills-badge">
            APM · {skill.packageSource || "package unknown"}
          </span>
        ) : null}
      </h4>
      <p>{skill.description}</p>
      {skill.apmIntegrity && (
        <p
          data-apm-integrity={skill.apmIntegrity.status}
          className={`skills-integrity skills-integrity--${skill.apmIntegrity.status}`}
        >
          {integrityMessage(skill.apmIntegrity)}
        </p>
      )}
      <p className="skills-tool-coverage">
        Found ·{" "}
        {skill.tools.length
          ? skill.tools.map((toolId) => toolNames[toolId]).join(", ")
          : "Coding-tool discovery unknown"}
        {skill.version ? ` · ${skill.version}` : ""}
      </p>
      {skill.paths.map((path) => (
        <p className="skills-path" key={path}>
          {path}
        </p>
      ))}
      {!skill.paths.includes(skill.resolvedPath) && (
        <p className="skills-path">Resolves to {skill.resolvedPath}</p>
      )}
      {skill.packageSource && (
        <p className="skills-path">Package: {skill.packageSource}</p>
      )}
      <button
        data-skill-detail
        className="ui-button ui-button--sm ui-button--secondary"
        disabled={busy}
        onClick={() => onReadDetail(skill.id)}
      >
        Read skill
      </button>
      {detail?.id === skill.id && (
        <section className="skills-detail" aria-label={`${skill.name} instructions`}>
          <div className="skills-heading">
            <h4>SKILL.md</h4>
            <button
              className="ui-button ui-button--sm ui-button--secondary"
              onClick={onCloseDetail}
            >
              Close text
            </button>
          </div>
          <pre data-skill-content>{detail.text}</pre>
        </section>
      )}
    </section>
  );
}

function SkillNameRows({
  groups,
  overlappingNames,
  busy,
  detail,
  onReadDetail,
  onCloseDetail,
}: Readonly<{
  groups: ReturnType<typeof skillNameGroups>;
  overlappingNames: ReadonlySet<string>;
  busy: boolean;
  detail: SkillDetailState;
  onReadDetail: (skillId: string) => void;
  onCloseDetail: () => void;
}>) {
  return (
    <>
      {groups.map(([name, sources]) => (
        <article key={name} data-skill-row={name} className="skills-row">
          <details>
            <summary className="skills-row-heading">
              <ChevronRight className="skills-chevron" size={15} aria-hidden="true" />
              <strong>{name}</strong>
              <span className="skills-badge">
                {sources.length} {sources.length === 1 ? "source" : "sources"}
              </span>
              {sources.some((entry) => entry.apmIntegrity?.status === "differs") && (
                <span
                  data-skill-modified
                  className="skills-badge skills-badge--modified"
                  title="A listed source’s SKILL.md differs from its recorded APM hash."
                >
                  <FileWarning size={12} aria-hidden="true" /> File differs
                </span>
              )}
              {overlappingNames.has(name) && (
                <span
                  data-skill-overlap
                  className="skills-badge skills-badge--overlap"
                  title="This name has separate local and plugin sources. Local means ownership is unrecorded; it does not prove manual installation. Other sources may be hidden by filters."
                >
                  <Copy size={12} aria-hidden="true" /> Local + plugin
                </span>
              )}
            </summary>
            <div className="skills-row-body">
              {sources.map((skill) => (
                <SkillSourceCard
                  key={skill.id}
                  name={name}
                  skill={skill}
                  busy={busy}
                  detail={detail}
                  onReadDetail={onReadDetail}
                  onCloseDetail={onCloseDetail}
                />
              ))}
            </div>
          </details>
        </article>
      ))}
    </>
  );
}

function SkillPreviewCard({
  preview,
  busy,
  onInstall,
}: Readonly<{
  preview: SkillPreview;
  busy: boolean;
  onInstall: () => void;
}>) {
  return (
    <div className="skills-preview">
      <h4>
        {preview.available ? "Review addition" : "Installation unavailable"}
      </h4>
      <p>
        <strong>
          {preview.scope === "personal" ? "Personal" : "Workspace"}
        </strong>{" "}
        · {preview.destination}
      </p>
      <p>{preview.available ? preview.summary : preview.reason}</p>
      {preview.available ? (
        <>
          <ul>
            {preview.paths.map((path) => (
              <li key={path}>
                <code>{path}</code>
              </li>
            ))}
          </ul>
          <button
            data-install-skill
            className="ui-button ui-button--md ui-button--primary"
            disabled={busy}
            onClick={onInstall}
          >
            Install skill…
          </button>
        </>
      ) : (
        <>
          <p>
            Run this yourself in the intended directory if you want APM to
            perform the broader operation:
          </p>
          <pre>{preview.command}</pre>
        </>
      )}
    </div>
  );
}

function SkillAddSection({
  currentWorkspacePath,
  busy,
  form,
  onScopeChange,
  onSourceChange,
  onPickFolder,
  onReview,
  onInstall,
}: Readonly<{
  currentWorkspacePath: string | null;
  busy: boolean;
  form: Readonly<{ scope: SkillScope; source: string; preview: SkillPreview | null }>;
  onScopeChange: (scope: SkillScope) => void;
  onSourceChange: (source: string) => void;
  onPickFolder: () => void;
  onReview: () => void;
  onInstall: () => void;
}>) {
  return (
    <section className="skills-add" aria-label="Add skill">
      <h3>Add a skill</h3>
      <label>
        <span>Install for</span>
        <select
          className="ui-input"
          disabled={busy}
          value={form.scope}
          onChange={(event) => onScopeChange(event.target.value as SkillScope)}
        >
          <option value="workspace" disabled={!currentWorkspacePath}>
            Workspace
          </option>
          <option value="personal">Personal</option>
        </select>
      </label>
      <p>
        {form.scope === "workspace"
          ? currentWorkspacePath || "Open a workspace first."
          : "Personal skills may be available across your projects."}
      </p>
      <label>
        <span>Source</span>
        <input
          className="ui-input"
          disabled={busy}
          value={form.source}
          placeholder="GitHub owner/repository or choose a local skill"
          onChange={(event) => onSourceChange(event.target.value)}
        />
      </label>
      <div className="skills-actions">
        <button
          data-pick-skill
          className="ui-button ui-button--md ui-button--secondary"
          disabled={busy}
          onClick={onPickFolder}
        >
          Choose folder…
        </button>
        <button
          data-review-skill
          className="ui-button ui-button--md ui-button--secondary"
          disabled={
            busy ||
            !form.source ||
            (form.scope === "workspace" && !currentWorkspacePath)
          }
          onClick={onReview}
        >
          Review addition
        </button>
      </div>
      <p>
        Initial install support: local single-skill directories for Codex
        through APM with the required install options. Other sources show a
        terminal command when a complete review is unavailable.
      </p>
      {form.preview && (
        <SkillPreviewCard
          preview={form.preview}
          busy={busy}
          onInstall={onInstall}
        />
      )}
    </section>
  );
}

function SkillCoverageSection({
  inventory,
}: Readonly<{ inventory: SkillInventory }>) {
  const diagnostics = keyedItems(inventory.diagnostics, (text) => text);
  const roots = keyedItems(inventory.roots, (root) => `${root.scope}:${root.path}`);
  return (
    <details className="skills-coverage">
      <summary>Discovery coverage and source roots</summary>
      <p className="skills-group-caption">
        Skills are grouped by recorded plugin, with other files under Local
        skills. Expand a skill to inspect its sources. Local + plugin marks a
        name found in both, even if another source is hidden by filters.
        Matching names may have different instructions. Found does not mean
        loaded or enabled. APM comparisons check SKILL.md only, at refresh time;
        companion resources and package authenticity are outside this
        comparison.
      </p>
      <p>
        Found on disk does not confirm that a coding tool loaded or used a
        skill. Sources retain their scopes, paths and versions; effective
        precedence is unknown.
      </p>
      <ul>
        {diagnostics.map(({ key, item }) => (
          <li key={key}>{item}</li>
        ))}
      </ul>
      <ul>
        {roots.map(({ key, item: root }) => (
          <li key={key}>
            {root.scope}: <code>{root.path}</code>
          </li>
        ))}
      </ul>
    </details>
  );
}

export default function SkillsSettings({
  currentWorkspacePath,
}: Readonly<{
  currentWorkspacePath: string | null;
}>) {
  const [inventory, setInventory] = useState<SkillInventory | null>(null);
  const [apmPath, setApmPath] = useState("");
  const [query, setQuery] = useState("");
  const [tool, setTool] = useState("");
  const [filterScope, setFilterScope] = useState("");
  const [changedOnly, setChangedOnly] = useState(false);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState("");
  const [error, setError] = useState("");
  const [adding, setAdding] = useState(false);
  const [scope, setScope] = useState<SkillScope>(
    currentWorkspacePath ? "workspace" : "personal",
  );
  const [source, setSource] = useState("");
  const [preview, setPreview] = useState<SkillPreview | null>(null);
  const [detail, setDetail] = useState<SkillDetailState>(null);
  const generation = useRef(0);

  const load = async () => {
    const request = ++generation.current;
    setBusy(true);
    setError("");
    try {
      const result = await window.orkworks.getSkillInventory();
      if (generation.current === request) {
        setInventory(result);
        setApmPath(result.apm?.executableOverride || "");
      }
    } catch (error_) {
      if (generation.current === request) setError(message(error_));
    } finally {
      if (generation.current === request) setBusy(false);
    }
  };

  useEffect(() => {
    if (!currentWorkspacePath) setScope("personal");
    setStatus("");
    setInventory(null);
    setDetail(null);
    setPreview((value) => (value?.scope === "workspace" ? null : value));
    void load();
    return () => {
      generation.current++;
    };
  }, [currentWorkspacePath]);

  const perform = async (action: () => Promise<void>) => {
    const request = generation.current;
    setBusy(true);
    setError("");
    try {
      await action();
    } catch (error_) {
      if (request === generation.current) setError(message(error_));
    } finally {
      if (request === generation.current) setBusy(false);
    }
  };

  const saveApm = () =>
    perform(async () => {
      await window.orkworks.saveApmExecutable(apmPath);
      setPreview(null);
      await load();
    });

  const pickFolder = () =>
    perform(async () => {
      const path = await window.orkworks.pickSkillSource();
      if (path) {
        setSource(path);
        setPreview(null);
      }
    });

  const review = () =>
    perform(async () => {
      const request = generation.current;
      const result = await window.orkworks.previewSkillAdd({
        scope,
        source,
        target: "codex",
        expectedWorkspace: currentWorkspacePath,
      });
      if (request === generation.current) setPreview(result);
    });

  const install = () =>
    perform(async () => {
      if (!preview?.id) return;
      const request = generation.current;
      const result = await window.orkworks.installSkillAdd(preview.id);
      if (request === generation.current) {
        setStatus(result.message);
        setPreview(null);
      }
      // Even a failed APM operation may have written files.
      await load();
    });

  const readDetail = (skillId: string) =>
    void perform(async () => {
      const request = generation.current;
      const text = await window.orkworks.readSkillDetail(skillId);
      if (request === generation.current) setDetail({ id: skillId, text });
    });

  const allSkills = inventory?.skills || [];
  const filtered = filterSkills(allSkills, { query, tool, filterScope, changedOnly });
  const skillCount = new Set(filtered.map(({ name }) => name)).size;
  const { pluginGroups, localGroups } = partitionSkills(filtered);
  const overlappingNames = findOverlappingNames(allSkills);

  return (
    <section className="skills-settings" aria-label="Skills">
      <div className="skills-heading">
        <div>
          <h2 data-shell-page-heading tabIndex={-1}>Skills</h2>
          <p>
            See where your skills come from and add them to a workspace or your
            personal setup.
          </p>
        </div>
        <div className="skills-actions">
          <button
            className="ui-button ui-button--md ui-button--secondary"
            disabled={busy}
            onClick={() => void load()}
          >
            <RefreshCw size={14} aria-hidden="true" /> Refresh
          </button>
          <button
            data-add-skill
            className="ui-button ui-button--md ui-button--primary"
            disabled={busy || !inventory?.apm?.compatible}
            aria-expanded={adding}
            onClick={() => setAdding(!adding)}
          >
            <Plus size={14} aria-hidden="true" /> {adding ? "Cancel addition" : "Add skill"}
          </button>
        </div>
      </div>
      <div role="status" aria-live="polite">
        {busy ? "Working…" : status}
      </div>
      {error && <p role="alert">{error}</p>}
      <div className="skills-filters">
        <label>
          <span>Search skills</span>
          <input
            className="ui-input"
            aria-label="Search skills"
            placeholder="Find a skill by name, plugin, package, description, or path…"
            type="search"
            value={query}
            onChange={(event) => setQuery(event.target.value)}
          />
        </label>
        <label>
          <span>Coding tool</span>
          <select
            className="ui-input"
            aria-label="Coding tool"
            value={tool}
            onChange={(event) => setTool(event.target.value)}
          >
            <option value="">All coding tools</option>
            {Object.entries(toolNames).map(([id, name]) => (
              <option key={id} value={id}>
                {name}
              </option>
            ))}
          </select>
        </label>
        <label>
          <span>Scope</span>
          <select
            className="ui-input"
            aria-label="Scope"
            value={filterScope}
            onChange={(event) => setFilterScope(event.target.value)}
          >
            <option value="">All scopes</option>
            <option value="workspace">Workspace</option>
            <option value="personal">Personal</option>
          </select>
        </label>
        <label className="skills-changed-filter">
          <input
            type="checkbox"
            aria-label="Changed only"
            checked={changedOnly}
            onChange={(event) => setChangedOnly(event.target.checked)}
          />
          <span>Changed only</span>
        </label>
      </div>
      <p className="skills-group-caption">
        {currentWorkspacePath
          ? `Workspace: ${currentWorkspacePath}`
          : "Open a workspace to include its skills."}
      </p>
      {adding && (
        <SkillAddSection
          currentWorkspacePath={currentWorkspacePath}
          busy={busy}
          form={{ scope, source, preview }}
          onScopeChange={(nextScope) => {
            setScope(nextScope);
            setPreview(null);
          }}
          onSourceChange={(nextSource) => {
            setSource(nextSource);
            setPreview(null);
          }}
          onPickFolder={() => void pickFolder()}
          onReview={() => void review()}
          onInstall={() => void install()}
        />
      )}
      <section className="skills-group" aria-label="Discovered skills">
        <h3 data-skill-counts>
          {skillCount} {skillCount === 1 ? "skill" : "skills"}
          <span>· {filtered.length} {filtered.length === 1 ? "source" : "sources"}</span>
        </h3>
        {skillCount === 0 && (
          <p>{emptySkillsMessage(inventory, changedOnly)}</p>
        )}
        {pluginGroups.length > 0 && (
          <details data-plugin-skills className="skills-installation-group" aria-label="Plugins">
            <summary className="skills-section-heading">
              <ChevronRight className="skills-chevron" size={15} aria-hidden="true" />
              <Package size={16} aria-hidden="true" />
              <h3>Plugins <span>{pluginGroups.length}</span></h3>
            </summary>
            {pluginGroups.map(([plugin, entries]) => {
              const groups = skillNameGroups(entries);
              return (
                <details key={plugin} data-skill-plugin={plugin} className="skills-plugin" aria-label={`Plugin: ${plugin}`}>
                  <summary className="skills-plugin-heading">
                    <ChevronRight className="skills-chevron" size={15} aria-hidden="true" />
                    <h4>
                      <Package size={14} aria-hidden="true" />
                      {plugin}
                      <span className="skills-badge">
                        {groups.length} {groups.length === 1 ? "skill" : "skills"}
                      </span>
                    </h4>
                  </summary>
                  <SkillNameRows
                    groups={groups}
                    overlappingNames={overlappingNames}
                    busy={busy}
                    detail={detail}
                    onReadDetail={readDetail}
                    onCloseDetail={() => setDetail(null)}
                  />
                </details>
              );
            })}
          </details>
        )}
        {localGroups.length > 0 && (
          <details data-local-skills className="skills-installation-group" aria-label="Local skills">
            <summary className="skills-section-heading">
              <ChevronRight className="skills-chevron" size={15} aria-hidden="true" />
              <h3>Local skills <span>{localGroups.length}</span></h3>
            </summary>
            <p className="skills-group-caption">No recorded plugin ownership. These may include manually installed or APM-generated files.</p>
            <SkillNameRows
              groups={localGroups}
              overlappingNames={overlappingNames}
              busy={busy}
              detail={detail}
              onReadDetail={readDetail}
              onCloseDetail={() => setDetail(null)}
            />
          </details>
        )}
      </section>
      <details data-apm-settings className="skills-apm" aria-label="APM configuration">
        <summary className="skills-section-heading">
          <ChevronRight className="skills-chevron" size={15} aria-hidden="true" />
          <h3>APM configuration</h3>
        </summary>
        <div className="skills-apm-body">
          <div className="skills-heading">
            <button data-check-apm className="ui-button ui-button--md ui-button--secondary" disabled={busy} onClick={() => void load()}>
              <RefreshCw size={14} aria-hidden="true" /> Check again
            </button>
          </div>
          <p>{inventory?.apm?.message || "Checking APM availability…"}</p>
          {inventory?.apm?.path && <p className="skills-path">Executable: {inventory.apm.path}</p>}
          {inventory?.apm?.version && <p>Version: {inventory.apm.version}</p>}
          <label>
            <span>APM executable path</span>
            <input
              aria-label="APM executable path"
              className="ui-input"
              value={apmPath}
              disabled={busy}
              placeholder="Automatic detection from desktop PATH"
              onChange={(event) => setApmPath(event.target.value)}
            />
          </label>
          <p className="skills-group-caption">Optional absolute path. Leave empty to use desktop PATH. Saving checks the selected executable, which runs as your user.</p>
          <button
            data-save-apm
            className="ui-button ui-button--md ui-button--secondary"
            disabled={busy || !inventory || apmPath === (inventory.apm?.executableOverride || "")}
            onClick={() => void saveApm()}
          >
            Save path and check
          </button>
          <p className="skills-group-caption">Reviewed installs support local standalone skills for Codex when APM provides the required install options. Install or update APM separately. Skill browsing works without APM.</p>
        </div>
      </details>
      {inventory && <SkillCoverageSection inventory={inventory} />}
    </section>
  );
}
