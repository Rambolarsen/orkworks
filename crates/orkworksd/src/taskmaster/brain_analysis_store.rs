//! Persistence, validation, deterministic scoring, and background usage budget
//! for single-flow Brain Analysis (#3045 / ADR 0133).

use super::proposed_change::is_forbidden_invisible;
use super::readiness_rubric::{ReadinessRubric, CONCEPT_IDS};
use super::TargetSurface;
use crate::workflow_observations::Impact;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub(crate) const MAX_BRAIN_ANALYSIS_SNAPSHOTS: usize = 50;
pub(crate) const DEFAULT_MAX_BACKGROUND_RUNS_PER_DAY: u32 = 4;

const BRAIN_ANALYSIS_FORMAT_VERSION: u8 = 1;
pub(crate) const BRAIN_ANALYSIS_FILENAME: &str = "brain-analysis.json";
const BACKGROUND_USAGE_FILENAME: &str = "brain-analysis-usage.json";
const BACKGROUND_USAGE_LOCK_FILENAME: &str = "brain-analysis-usage.lock";

const MAX_RAW_OUTPUT_BYTES: usize = 256 * 1024;
const MAX_STORE_FILE_BYTES: usize = 8 * 1024 * 1024;
const MAX_USAGE_FILE_BYTES: usize = 16 * 1024;

pub(super) const MAX_SUMMARY_CHARS: usize = 1_000;
pub(super) const MAX_RATIONALE_CHARS: usize = 1_000;
pub(super) const MAX_NEXT_STEP_CHARS: usize = 500;
pub(super) const MAX_TITLE_CHARS: usize = 160;
pub(super) const MAX_REC_SUMMARY_CHARS: usize = 600;
pub(super) const MAX_PROPOSED_IMPROVEMENT_CHARS: usize = 1_500;
pub(super) const MAX_EXPECTED_BENEFIT_CHARS: usize = 400;
pub(super) const MAX_VERIFICATION_HINT_CHARS: usize = 400;
const MAX_RECOMMENDATIONS: usize = 5;
const MAX_REC_CONCEPTS: usize = 3;
pub(super) const MAX_EVIDENCE_PATHS: usize = 8;
pub(super) const MAX_EVIDENCE_PATH_BYTES: usize = 512;

static STORE_WRITE_LOCK: Mutex<()> = Mutex::new(());
static USAGE_WRITE_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct BrainAnalysisOutput {
    pub summary: String,
    pub concepts: Vec<ConceptRating>,
    pub recommendations: Vec<ProposedBrainRecommendation>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct FocusedBrainAnalysisOutput {
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recommendation: Option<ProposedBrainRecommendation>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ConceptRating {
    pub concept_id: String,
    pub maturity: Option<u8>,
    pub rationale: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_step: Option<String>,
    #[serde(default)]
    pub evidence_paths: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ProposedBrainRecommendation {
    pub title: String,
    pub summary: String,
    pub proposed_improvement: String,
    pub expected_benefit: String,
    pub target_surface: TargetSurface,
    pub priority: Impact,
    pub concept_ids: Vec<String>,
    #[serde(default)]
    pub evidence_paths: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification_hint: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BrainAnalysisSnapshot {
    pub id: String,
    pub started_at: String,
    pub completed_at: String,
    pub provider: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_head: Option<String>,
    pub bundle_version: String,
    pub summary: String,
    pub concepts: Vec<ConceptRating>,
    pub coverage: u8,
    pub overall_score: Option<u8>,
    #[serde(default)]
    pub recommendation_ids: Vec<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum BrainAnalysisRunState {
    Idle,
    Running,
    Succeeded,
    Failed,
    Cancelled,
    Blocked,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BrainAnalysisRunRecord {
    pub id: String,
    pub state: BrainAnalysisRunState,
    pub is_manual: bool,
    pub provider: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    pub started_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus_concept_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus_snapshot_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome_note: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub published_recommendation_ids: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BrainAnalysisFile {
    pub format_version: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_run: Option<BrainAnalysisRunRecord>,
    #[serde(default)]
    pub snapshots: Vec<BrainAnalysisSnapshot>,
}

impl Default for BrainAnalysisFile {
    fn default() -> Self {
        Self {
            format_version: BRAIN_ANALYSIS_FORMAT_VERSION,
            current_run: None,
            snapshots: Vec::new(),
        }
    }
}

impl BrainAnalysisFile {
    pub(crate) fn latest_snapshot(&self) -> Option<&BrainAnalysisSnapshot> {
        self.snapshots.last()
    }

    pub(crate) fn previous_snapshot(&self) -> Option<&BrainAnalysisSnapshot> {
        if self.snapshots.len() >= 2 {
            self.snapshots.get(self.snapshots.len() - 2)
        } else {
            None
        }
    }
}

// Only truncate already validated text. Preserve short fields unchanged;
// when cutting long fields, prefer complete words without splitting UTF-8.
fn bound_text(value: &mut String, max_chars: usize) {
    if value.chars().count() <= max_chars {
        return;
    }
    let trimmed = value.trim();
    let bounded = match trimmed.char_indices().nth(max_chars) {
        Some((end, next)) => {
            let prefix = &trimmed[..end];
            if next.is_whitespace() {
                prefix
            } else {
                prefix
                    .rsplit_once(char::is_whitespace)
                    .map(|(complete, _)| complete)
                    .filter(|complete| !complete.is_empty())
                    .unwrap_or(prefix)
            }
        }
        None => trimmed,
    };
    *value = bounded.trim_end().to_owned();
}

fn validate_single_line_text(
    field: &str,
    value: &mut String,
    max_chars: usize,
) -> Result<(), String> {
    if value.trim().is_empty() {
        return Err(format!("{field} must not be empty"));
    }
    if value
        .chars()
        .any(|c| c.is_control() || is_forbidden_invisible(c))
    {
        return Err(format!("{field} contains disallowed control characters"));
    }
    bound_text(value, max_chars);
    Ok(())
}

fn has_disallowed_prose_char(c: char) -> bool {
    (c.is_control() && c != '\n' && c != '\t') || is_forbidden_invisible(c)
}

fn validate_prose_text(field: &str, value: &mut String, max_chars: usize) -> Result<(), String> {
    if value.trim().is_empty() {
        return Err(format!("{field} must not be empty"));
    }
    if value.chars().any(has_disallowed_prose_char) {
        return Err(format!("{field} contains disallowed control characters"));
    }
    bound_text(value, max_chars);
    Ok(())
}

fn validate_optional_prose_text(
    field: &str,
    value: Option<String>,
    max_chars: usize,
) -> Result<Option<String>, String> {
    let Some(mut text) = value else {
        return Ok(None);
    };
    if text.chars().any(has_disallowed_prose_char) {
        return Err(format!("{field} contains disallowed control characters"));
    }
    if text.trim().is_empty() {
        return Ok(None);
    }
    bound_text(&mut text, max_chars);
    Ok(Some(text))
}

fn is_digits_non_empty(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn is_line_citation(suffix: &str) -> bool {
    if is_digits_non_empty(suffix) {
        return true;
    }
    if let Some((start, end)) = suffix.split_once('-') {
        return is_digits_non_empty(start) && is_digits_non_empty(end);
    }
    if let Some((line, col)) = suffix.split_once(':') {
        return is_digits_non_empty(line) && is_digits_non_empty(col);
    }
    false
}

fn is_windows_drive_prefix(prefix: &str) -> bool {
    prefix.len() == 1 && prefix.bytes().all(|b| b.is_ascii_alphabetic())
}

fn normalize_and_validate_evidence_path(field: &str, raw_path: &str) -> Result<String, String> {
    if raw_path.is_empty() || raw_path.len() > MAX_EVIDENCE_PATH_BYTES {
        return Err(format!("{field} contains an empty or oversized path"));
    }
    if raw_path
        .chars()
        .any(|c| c.is_control() || is_forbidden_invisible(c))
    {
        return Err(format!("{field} path contains disallowed characters"));
    }
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return Err(format!("{field} contains an empty or oversized path"));
    }
    if trimmed.starts_with('/') || trimmed.contains('\\') {
        return Err(format!("{field} contains an unsafe path: {raw_path}"));
    }

    let without_dot = trimmed.strip_prefix("./").unwrap_or(trimmed);
    let without_trailing_slash = without_dot.strip_suffix('/').unwrap_or(without_dot);
    let normalized = match without_trailing_slash.split_once(':') {
        Some((base, suffix)) => {
            if !base.is_empty() && !is_windows_drive_prefix(base) && is_line_citation(suffix) {
                base.strip_suffix('/').unwrap_or(base)
            } else {
                return Err(format!("{field} contains an unsafe path: {raw_path}"));
            }
        }
        None => without_trailing_slash,
    };

    if normalized.is_empty() {
        return Err(format!(
            "{field} contains an invalid path segment in: {raw_path}"
        ));
    }
    for segment in normalized.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(format!(
                "{field} contains an invalid path segment in: {raw_path}"
            ));
        }
    }
    Ok(normalized.to_string())
}

fn validate_evidence_paths(field: &str, paths: Vec<String>) -> Result<Vec<String>, String> {
    let capacity = paths.len().min(MAX_EVIDENCE_PATHS);
    let mut seen = HashSet::with_capacity(capacity);
    let mut deduped = Vec::with_capacity(capacity);
    for path in paths {
        // Check even entries beyond the retained cap; never hide unsafe paths.
        let normalized = normalize_and_validate_evidence_path(field, &path)?;
        if deduped.len() < MAX_EVIDENCE_PATHS && seen.insert(normalized.clone()) {
            deduped.push(normalized);
        }
    }
    Ok(deduped)
}

fn validate_proposed_recommendation(
    rec: &mut ProposedBrainRecommendation,
    expected_set: &HashSet<&str>,
) -> Result<(), String> {
    validate_single_line_text("recommendation.title", &mut rec.title, MAX_TITLE_CHARS)?;
    validate_prose_text(
        "recommendation.summary",
        &mut rec.summary,
        MAX_REC_SUMMARY_CHARS,
    )?;
    validate_prose_text(
        "recommendation.proposedImprovement",
        &mut rec.proposed_improvement,
        MAX_PROPOSED_IMPROVEMENT_CHARS,
    )?;
    validate_prose_text(
        "recommendation.expectedBenefit",
        &mut rec.expected_benefit,
        MAX_EXPECTED_BENEFIT_CHARS,
    )?;
    rec.verification_hint = validate_optional_prose_text(
        "recommendation.verificationHint",
        rec.verification_hint.take(),
        MAX_VERIFICATION_HINT_CHARS,
    )?;
    if rec.concept_ids.is_empty() || rec.concept_ids.len() > MAX_REC_CONCEPTS {
        return Err(format!(
            "recommendation.conceptIds must contain between 1 and {MAX_REC_CONCEPTS} concepts"
        ));
    }
    let mut seen_concepts = HashSet::with_capacity(rec.concept_ids.len());
    for concept_id in &rec.concept_ids {
        if !expected_set.contains(concept_id.as_str()) {
            return Err(format!("unknown recommendation concept ID: {concept_id}"));
        }
        if !seen_concepts.insert(concept_id.as_str()) {
            return Err(format!("duplicate recommendation concept ID: {concept_id}"));
        }
    }
    let paths = std::mem::take(&mut rec.evidence_paths);
    rec.evidence_paths = validate_evidence_paths("recommendation.evidencePaths", paths)?;
    Ok(())
}

pub(crate) fn validate_focused_output(
    raw_json: &str,
    rubric: &ReadinessRubric,
    focus_concept_id: &str,
) -> Result<FocusedBrainAnalysisOutput, String> {
    if raw_json.len() > MAX_RAW_OUTPUT_BYTES {
        return Err("brain analysis output exceeds maximum size".into());
    }
    let expected_ids: Vec<&str> = rubric
        .concepts
        .iter()
        .map(|concept| concept.concept_id.as_str())
        .collect();
    let expected_set: HashSet<&str> = expected_ids.iter().copied().collect();
    let canonical_set: HashSet<&str> = CONCEPT_IDS.iter().copied().collect();
    if expected_ids.len() != CONCEPT_IDS.len() || expected_set != canonical_set {
        return Err("readiness rubric must contain all 14 canonical concepts".into());
    }
    if !expected_set.contains(focus_concept_id) {
        return Err(format!("unknown focused concept ID: {focus_concept_id}"));
    }

    let mut output: FocusedBrainAnalysisOutput = serde_json::from_str(raw_json)
        .map_err(|error| format!("invalid focused brain analysis JSON: {error}"))?;

    validate_prose_text("summary", &mut output.summary, MAX_SUMMARY_CHARS)?;

    if let Some(rec) = output.recommendation.as_mut() {
        validate_proposed_recommendation(rec, &expected_set)?;
        let Some(pos) = rec.concept_ids.iter().position(|id| id == focus_concept_id) else {
            return Err(format!(
                "focused recommendation must include concept ID `{focus_concept_id}`"
            ));
        };
        if pos > 0 {
            let focused = rec.concept_ids.remove(pos);
            rec.concept_ids.insert(0, focused);
        }
    }

    Ok(output)
}

pub(crate) fn validate_and_score(
    raw_json: &str,
    rubric: &ReadinessRubric,
) -> Result<(BrainAnalysisOutput, u8, Option<u8>), String> {
    if raw_json.len() > MAX_RAW_OUTPUT_BYTES {
        return Err("brain analysis output exceeds maximum size".into());
    }
    let expected_ids: Vec<&str> = rubric
        .concepts
        .iter()
        .map(|concept| concept.concept_id.as_str())
        .collect();
    let expected_set: HashSet<&str> = expected_ids.iter().copied().collect();
    let canonical_set: HashSet<&str> = CONCEPT_IDS.iter().copied().collect();
    if expected_ids.len() != CONCEPT_IDS.len() || expected_set != canonical_set {
        return Err("readiness rubric must contain all 14 canonical concepts".into());
    }

    let mut output: BrainAnalysisOutput = serde_json::from_str(raw_json)
        .map_err(|error| format!("invalid brain analysis JSON: {error}"))?;

    validate_prose_text("summary", &mut output.summary, MAX_SUMMARY_CHARS)?;

    if output.concepts.len() != expected_ids.len() {
        return Err(format!(
            "expected {} concept ratings, found {}",
            expected_ids.len(),
            output.concepts.len()
        ));
    }

    let mut by_concept: HashMap<String, ConceptRating> = HashMap::with_capacity(expected_ids.len());
    for mut rating in output.concepts {
        if !expected_set.contains(rating.concept_id.as_str()) {
            return Err(format!("unknown concept ID: {}", rating.concept_id));
        }
        if let Some(maturity) = rating.maturity {
            if maturity > 4 {
                return Err(format!(
                    "concept {} maturity {} exceeds maximum of 4",
                    rating.concept_id, maturity
                ));
            }
        }
        validate_prose_text(
            "concept.rationale",
            &mut rating.rationale,
            MAX_RATIONALE_CHARS,
        )?;
        rating.next_step = validate_optional_prose_text(
            "concept.nextStep",
            rating.next_step,
            MAX_NEXT_STEP_CHARS,
        )?;
        rating.evidence_paths =
            validate_evidence_paths("concept.evidencePaths", rating.evidence_paths)?;
        if by_concept
            .insert(rating.concept_id.clone(), rating)
            .is_some()
        {
            return Err("duplicate concept rating in brain analysis output".into());
        }
    }

    let mut ordered_concepts = Vec::with_capacity(expected_ids.len());
    for id in &expected_ids {
        let rating = by_concept
            .remove(*id)
            .ok_or_else(|| format!("missing concept rating: {id}"))?;
        ordered_concepts.push(rating);
    }
    output.concepts = ordered_concepts;

    if output.recommendations.len() > MAX_RECOMMENDATIONS {
        return Err(format!(
            "recommendations count {} exceeds maximum of {MAX_RECOMMENDATIONS}",
            output.recommendations.len()
        ));
    }

    for rec in &mut output.recommendations {
        validate_proposed_recommendation(rec, &expected_set)?;
    }

    let mut coverage: u8 = 0;
    let mut sum: u32 = 0;
    for concept in &output.concepts {
        if let Some(maturity) = concept.maturity {
            coverage += 1;
            sum += u32::from(maturity);
        }
    }
    let overall_score = if coverage > 0 {
        let c = u32::from(coverage);
        Some(((sum * 100 + c * 2) / (c * 4)) as u8)
    } else {
        None
    };

    Ok((output, coverage, overall_score))
}

fn read_json_optional<T: DeserializeOwned>(
    path: &Path,
    max_bytes: usize,
) -> Result<Option<T>, String> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("failed to open {}: {error}", path.display())),
    };
    let mut bytes = Vec::new();
    file.take((max_bytes + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("failed to read {}: {error}", path.display()))?;
    if bytes.len() > max_bytes {
        return Err(format!("{} exceeds size limit", path.display()));
    }
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|error| format!("failed to parse {}: {error}", path.display()))
}

fn write_json_atomic(
    dir: &Path,
    target: &Path,
    value: &impl Serialize,
    max_bytes: usize,
) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(value)
        .map_err(|error| format!("failed to serialize JSON: {error}"))?;
    if bytes.len() > max_bytes {
        return Err(format!("{} exceeds size limit", target.display()));
    }
    fs::create_dir_all(dir)
        .map_err(|error| format!("failed to create directory {}: {error}", dir.display()))?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)
        .map_err(|error| format!("failed to stage temp file in {}: {error}", dir.display()))?;
    tmp.write_all(&bytes)
        .and_then(|_| tmp.as_file().sync_all())
        .map_err(|error| format!("failed to write staged file {}: {error}", target.display()))?;
    let tmp_path = tmp.into_temp_path();
    crate::harness::integration::atomic_replace(&tmp_path, target, target.exists())
        .map_err(|error| format!("failed to atomically replace {}: {error}", target.display()))?;
    #[cfg(not(windows))]
    if let Ok(directory) = fs::File::open(dir) {
        let _ = directory.sync_all();
    }
    Ok(())
}

pub(crate) struct BrainAnalysisStore {
    root: PathBuf,
}

impl BrainAnalysisStore {
    pub(crate) fn open(workspace_metadata_root: &Path) -> Self {
        Self {
            root: workspace_metadata_root.to_path_buf(),
        }
    }

    pub(crate) fn path(&self) -> PathBuf {
        self.root.join(BRAIN_ANALYSIS_FILENAME)
    }

    pub(crate) fn load(&self) -> Result<BrainAnalysisFile, String> {
        let state = read_json_optional::<BrainAnalysisFile>(&self.path(), MAX_STORE_FILE_BYTES)?
            .unwrap_or_default();
        if state.format_version != BRAIN_ANALYSIS_FORMAT_VERSION {
            return Err(format!(
                "unsupported brain analysis store format version {}",
                state.format_version
            ));
        }
        Ok(state)
    }

    pub(crate) fn save_run(&self, run: BrainAnalysisRunRecord) -> Result<(), String> {
        let _guard = STORE_WRITE_LOCK
            .lock()
            .map_err(|_| "brain analysis store lock unavailable")?;
        let mut state = self.load()?;
        state.current_run = Some(run);
        write_json_atomic(&self.root, &self.path(), &state, MAX_STORE_FILE_BYTES)
    }

    #[cfg(test)]
    pub(crate) fn append_snapshot(&self, snapshot: BrainAnalysisSnapshot) -> Result<(), String> {
        let _guard = STORE_WRITE_LOCK
            .lock()
            .map_err(|_| "brain analysis store lock unavailable")?;
        let mut state = self.load()?;
        push_bounded_snapshot(&mut state.snapshots, snapshot)?;
        write_json_atomic(&self.root, &self.path(), &state, MAX_STORE_FILE_BYTES)
    }

    pub(crate) fn record_completed_run(
        &self,
        run: BrainAnalysisRunRecord,
        snapshot: BrainAnalysisSnapshot,
    ) -> Result<(), String> {
        let _guard = STORE_WRITE_LOCK
            .lock()
            .map_err(|_| "brain analysis store lock unavailable")?;
        let mut state = self.load()?;
        push_bounded_snapshot(&mut state.snapshots, snapshot)?;
        state.current_run = Some(run);
        write_json_atomic(&self.root, &self.path(), &state, MAX_STORE_FILE_BYTES)
    }
}

fn push_bounded_snapshot(
    snapshots: &mut Vec<BrainAnalysisSnapshot>,
    snapshot: BrainAnalysisSnapshot,
) -> Result<(), String> {
    if let Some(existing) = snapshots.iter().find(|item| item.id == snapshot.id) {
        return if existing == &snapshot {
            Ok(())
        } else {
            Err(format!(
                "conflicting brain analysis snapshot id: {}",
                snapshot.id
            ))
        };
    }
    snapshots.push(snapshot);
    if snapshots.len() > MAX_BRAIN_ANALYSIS_SNAPSHOTS {
        let excess = snapshots.len() - MAX_BRAIN_ANALYSIS_SNAPSHOTS;
        snapshots.drain(0..excess);
    }
    Ok(())
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct BackgroundUsageFile {
    day_utc: String,
    count: u32,
}

struct UsageLockGuard {
    file: fs::File,
    _mem: std::sync::MutexGuard<'static, ()>,
}

impl Drop for UsageLockGuard {
    fn drop(&mut self) {
        let _ = fs2::FileExt::unlock(&self.file);
    }
}

pub(crate) struct BackgroundUsageStore {
    root: PathBuf,
}

impl BackgroundUsageStore {
    pub(crate) fn open(runtime_root: &Path) -> Self {
        Self {
            root: runtime_root.to_path_buf(),
        }
    }

    fn path(&self) -> PathBuf {
        self.root.join(BACKGROUND_USAGE_FILENAME)
    }

    fn lock_path(&self) -> PathBuf {
        self.root.join(BACKGROUND_USAGE_LOCK_FILENAME)
    }

    fn acquire_lock(&self) -> Result<UsageLockGuard, String> {
        let mem = USAGE_WRITE_LOCK
            .lock()
            .map_err(|_| "background usage store lock unavailable")?;
        fs::create_dir_all(&self.root)
            .map_err(|error| format!("failed to create usage directory: {error}"))?;
        let file = fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(self.lock_path())
            .map_err(|error| format!("failed to open background usage lock: {error}"))?;
        fs2::FileExt::lock_exclusive(&file)
            .map_err(|error| format!("failed to lock background usage file: {error}"))?;
        Ok(UsageLockGuard { file, _mem: mem })
    }

    fn count_for_day_unlocked(&self, today_utc: &str) -> Result<u32, String> {
        let state = read_json_optional::<BackgroundUsageFile>(&self.path(), MAX_USAGE_FILE_BYTES)?
            .unwrap_or_default();
        if state.day_utc == today_utc {
            Ok(state.count)
        } else {
            Ok(0)
        }
    }

    #[cfg(test)]
    pub(crate) fn count_for_day(&self, today_utc: &str) -> Result<u32, String> {
        let _guard = self.acquire_lock()?;
        self.count_for_day_unlocked(today_utc)
    }

    #[cfg(test)]
    pub(crate) fn can_run_background(
        &self,
        today_utc: &str,
        max_per_day: u32,
    ) -> Result<bool, String> {
        Ok(self.count_for_day(today_utc)? < max_per_day)
    }

    /// Atomically checks the daily cap and reserves one background run slot across
    /// both threads and concurrent OrkWorks sidecar processes.
    pub(crate) fn try_reserve_background_run(
        &self,
        today_utc: &str,
        max_per_day: u32,
    ) -> Result<bool, String> {
        let _guard = self.acquire_lock()?;
        let current = self.count_for_day_unlocked(today_utc)?;
        if current >= max_per_day {
            return Ok(false);
        }
        let updated = BackgroundUsageFile {
            day_utc: today_utc.to_string(),
            count: current.saturating_add(1),
        };
        write_json_atomic(&self.root, &self.path(), &updated, MAX_USAGE_FILE_BYTES)?;
        Ok(true)
    }

    /// Releases a previously reserved background run slot if run admission fails
    /// before launching the CLI task.
    pub(crate) fn release_background_run(&self, today_utc: &str) -> Result<(), String> {
        let _guard = self.acquire_lock()?;
        let current = self.count_for_day_unlocked(today_utc)?;
        if current == 0 {
            return Ok(());
        }
        let updated = BackgroundUsageFile {
            day_utc: today_utc.to_string(),
            count: current - 1,
        };
        write_json_atomic(&self.root, &self.path(), &updated, MAX_USAGE_FILE_BYTES)?;
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn record_background_run(&self, today_utc: &str) -> Result<u32, String> {
        let _guard = self.acquire_lock()?;
        let next = self.count_for_day_unlocked(today_utc)?.saturating_add(1);
        let updated = BackgroundUsageFile {
            day_utc: today_utc.to_string(),
            count: next,
        };
        write_json_atomic(&self.root, &self.path(), &updated, MAX_USAGE_FILE_BYTES)?;
        Ok(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::taskmaster::readiness_rubric::{RubricConcept, CONCEPT_IDS};

    fn test_rubric() -> ReadinessRubric {
        ReadinessRubric {
            id: "brain-agent-readiness".into(),
            revision: 1,
            concepts: CONCEPT_IDS
                .iter()
                .map(|id| RubricConcept {
                    concept_id: (*id).into(),
                    page_id: format!("concepts/{id}.md"),
                    page_sha256: "a".repeat(64),
                    levels: vec![
                        "Implicit".into(),
                        "Discoverable".into(),
                        "Usable".into(),
                        "Integrated".into(),
                        "Adaptive".into(),
                    ],
                })
                .collect(),
        }
    }

    fn make_concepts(maturities: &[Option<u8>]) -> Vec<serde_json::Value> {
        CONCEPT_IDS
            .iter()
            .zip(maturities.iter())
            .map(|(id, maturity)| {
                serde_json::json!({
                    "conceptId": id,
                    "maturity": maturity,
                    "rationale": format!("Observed evidence for {id}."),
                    "nextStep": format!("Improve {id} with concrete scripts."),
                    "evidencePaths": ["AGENTS.md", "scripts/verify-repo.sh"]
                })
            })
            .collect()
    }

    fn valid_payload(maturities: &[Option<u8>]) -> serde_json::Value {
        serde_json::json!({
            "summary": "Repository has solid agent instructions and room to improve verification.",
            "concepts": make_concepts(maturities),
            "recommendations": [
                {
                    "title": "Add deterministic verification script",
                    "summary": "Provide a single command to verify Rust and desktop checks.",
                    "proposedImprovement": "Run cargo test and edit scripts/verify-repo.sh to approve and execute every check before PR merge.\nInclude clear failure diagnostics.",
                    "expectedBenefit": "Agents verify changes reliably without guessing commands.",
                    "targetSurface": "tooling",
                    "priority": "high",
                    "conceptIds": ["verification", "feedback-loops"],
                    "evidencePaths": ["scripts/verify-repo.sh", "AGENTS.md"],
                    "verificationHint": "Run bash scripts/verify-repo.sh and confirm exit code 0."
                }
            ]
        })
    }

    fn make_snapshot(index: usize) -> BrainAnalysisSnapshot {
        BrainAnalysisSnapshot {
            id: format!("snap-{index:03}"),
            started_at: format!("2026-12-06T00:{:02}:00Z", index % 60),
            completed_at: format!("2026-12-06T00:{:02}:30Z", index % 60),
            provider: "codex".into(),
            model: "gpt-5.4".into(),
            reasoning_effort: Some("medium".into()),
            git_head: Some(format!("deadbeef{index:04}")),
            bundle_version: "brain-5".into(),
            summary: format!("Snapshot summary {index}"),
            concepts: CONCEPT_IDS
                .iter()
                .map(|id| ConceptRating {
                    concept_id: (*id).into(),
                    maturity: Some(3),
                    rationale: "Good coverage.".into(),
                    next_step: Some("Automate more checks.".into()),
                    evidence_paths: vec!["AGENTS.md".into()],
                })
                .collect(),
            coverage: 14,
            overall_score: Some(75),
            recommendation_ids: vec![format!("recommendation-{index:03}")],
        }
    }

    #[test]
    fn validate_and_score_computes_exact_score_for_14_of_14_concepts() {
        let rubric = test_rubric();

        // All 4s -> 100
        let raw_100 = serde_json::to_string(&valid_payload(&[Some(4); 14])).unwrap();
        let (out, coverage, score) = validate_and_score(&raw_100, &rubric).unwrap();
        assert_eq!(coverage, 14);
        assert_eq!(score, Some(100));
        assert_eq!(out.concepts.len(), 14);

        // All 0s -> 0
        let raw_0 = serde_json::to_string(&valid_payload(&[Some(0); 14])).unwrap();
        let (_, coverage, score) = validate_and_score(&raw_0, &rubric).unwrap();
        assert_eq!(coverage, 14);
        assert_eq!(score, Some(0));

        // Sum = 41 -> 100 * 41 / 56 = 73.214... -> 73
        let mut m41 = [Some(3); 14];
        m41[0] = Some(2);
        let raw_41 = serde_json::to_string(&valid_payload(&m41)).unwrap();
        let (_, coverage, score) = validate_and_score(&raw_41, &rubric).unwrap();
        assert_eq!(coverage, 14);
        assert_eq!(score, Some(73));

        // Sum = 42 -> 100 * 42 / 56 = 75.0 -> 75
        let raw_42 = serde_json::to_string(&valid_payload(&[Some(3); 14])).unwrap();
        let (_, coverage, score) = validate_and_score(&raw_42, &rubric).unwrap();
        assert_eq!(coverage, 14);
        assert_eq!(score, Some(75));
    }

    #[test]
    fn validate_and_score_computes_non_null_score_for_12_of_14_concepts() {
        let rubric = test_rubric();

        // 12 rated (11*3 + 2 = 35), 2 null -> 100 * 35 / 48 = 72.9166... -> 73
        let mut maturities = [Some(3); 14];
        maturities[0] = Some(2);
        maturities[12] = None;
        maturities[13] = None;
        let raw = serde_json::to_string(&valid_payload(&maturities)).unwrap();
        let (_, coverage, score) = validate_and_score(&raw, &rubric).unwrap();
        assert_eq!(coverage, 12);
        assert_eq!(score, Some(73));

        // 12 rated (9*3 + 3*2 = 33), 2 null -> 100 * 33 / 48 = 68.75 -> 69
        let mut maturities_69 = [Some(3); 14];
        maturities_69[0] = Some(2);
        maturities_69[1] = Some(2);
        maturities_69[2] = Some(2);
        maturities_69[12] = None;
        maturities_69[13] = None;
        let raw_69 = serde_json::to_string(&valid_payload(&maturities_69)).unwrap();
        let (_, coverage, score) = validate_and_score(&raw_69, &rubric).unwrap();
        assert_eq!(coverage, 12);
        assert_eq!(score, Some(69));
    }

    #[test]
    fn validate_and_score_returns_none_for_zero_of_14_concepts() {
        let rubric = test_rubric();
        let raw = serde_json::to_string(&valid_payload(&[None; 14])).unwrap();
        let (_, coverage, score) = validate_and_score(&raw, &rubric).unwrap();
        assert_eq!(coverage, 0);
        assert_eq!(score, None);
    }

    #[test]
    fn validate_and_score_canonicalizes_rubric_concept_order_and_allows_ordinary_english_prose() {
        let rubric = test_rubric();
        let mut payload = valid_payload(&[Some(3); 14]);
        payload["concepts"].as_array_mut().unwrap().reverse();
        let raw = serde_json::to_string(&payload).unwrap();

        let (output, coverage, score) = validate_and_score(&raw, &rubric).unwrap();
        assert_eq!(coverage, 14);
        assert_eq!(score, Some(75));
        let ordered_ids: Vec<&str> = output
            .concepts
            .iter()
            .map(|c| c.concept_id.as_str())
            .collect();
        assert_eq!(ordered_ids, CONCEPT_IDS);
        // Ordinary English prose with imperative verbs ("Run", "edit", "approve", "execute") is accepted.
        assert!(output.recommendations[0]
            .proposed_improvement
            .contains("Run cargo test"));
    }

    #[test]
    fn validate_and_score_rejects_structural_and_concept_violations() {
        let rubric = test_rubric();

        // Baseline valid payload succeeds
        let baseline = valid_payload(&[Some(2); 14]);
        assert!(validate_and_score(&serde_json::to_string(&baseline).unwrap(), &rubric).is_ok());

        // Malformed JSON
        assert!(validate_and_score("{not json", &rubric).is_err());

        // The raw output bound is still strict, before any truncation.
        let mut oversized = valid_payload(&[Some(2); 14]);
        oversized["summary"] = serde_json::json!("x".repeat(MAX_RAW_OUTPUT_BYTES));
        assert_eq!(
            validate_and_score(&oversized.to_string(), &rubric).unwrap_err(),
            "brain analysis output exceeds maximum size"
        );

        // Missing concept (13 instead of 14)
        let mut missing = valid_payload(&[Some(2); 14]);
        missing["concepts"].as_array_mut().unwrap().pop();
        assert!(validate_and_score(&serde_json::to_string(&missing).unwrap(), &rubric).is_err());

        // Duplicate concept (14 entries, one duplicated, one missing)
        let mut dup = valid_payload(&[Some(2); 14]);
        dup["concepts"][13]["conceptId"] = serde_json::json!(CONCEPT_IDS[0]);
        assert!(validate_and_score(&serde_json::to_string(&dup).unwrap(), &rubric).is_err());

        // Unknown concept ID
        let mut unknown = valid_payload(&[Some(2); 14]);
        unknown["concepts"][0]["conceptId"] = serde_json::json!("invented-concept");
        assert!(validate_and_score(&serde_json::to_string(&unknown).unwrap(), &rubric).is_err());

        // Maturity > 4
        let mut bad_maturity = valid_payload(&[Some(2); 14]);
        bad_maturity["concepts"][0]["maturity"] = serde_json::json!(5);
        assert!(
            validate_and_score(&serde_json::to_string(&bad_maturity).unwrap(), &rubric).is_err()
        );

        // > 5 recommendations
        let mut too_many_recs = valid_payload(&[Some(2); 14]);
        let template = too_many_recs["recommendations"][0].clone();
        too_many_recs["recommendations"] = serde_json::Value::Array(vec![template; 6]);
        assert!(
            validate_and_score(&serde_json::to_string(&too_many_recs).unwrap(), &rubric).is_err()
        );

        // Empty required summary
        let mut empty_summary = valid_payload(&[Some(2); 14]);
        empty_summary["summary"] = serde_json::json!("   ");
        assert!(
            validate_and_score(&serde_json::to_string(&empty_summary).unwrap(), &rubric).is_err()
        );

        let mut bad_rec_concepts = valid_payload(&[Some(2); 14]);
        bad_rec_concepts["recommendations"][0]["conceptIds"] = serde_json::json!([]);
        assert!(
            validate_and_score(&serde_json::to_string(&bad_rec_concepts).unwrap(), &rubric)
                .is_err()
        );

        let mut too_many_rec_concepts = valid_payload(&[Some(2); 14]);
        too_many_rec_concepts["recommendations"][0]["conceptIds"] = serde_json::json!([
            "verification",
            "observability",
            "change-safety",
            "feedback-loops"
        ]);
        assert!(validate_and_score(
            &serde_json::to_string(&too_many_rec_concepts).unwrap(),
            &rubric
        )
        .is_err());

        let mut dup_rec_concepts = valid_payload(&[Some(2); 14]);
        dup_rec_concepts["recommendations"][0]["conceptIds"] =
            serde_json::json!(["verification", "verification"]);
        assert!(
            validate_and_score(&serde_json::to_string(&dup_rec_concepts).unwrap(), &rubric)
                .is_err()
        );
    }

    #[test]
    fn validate_and_score_rejects_path_traversal_and_control_characters() {
        let rubric = test_rubric();

        // Baseline valid payload succeeds
        let baseline = valid_payload(&[Some(2); 14]);
        assert!(validate_and_score(&serde_json::to_string(&baseline).unwrap(), &rubric).is_ok());

        for bad_path in [
            "../secrets",
            "./../secrets",
            "src/../secrets",
            "/etc/passwd",
            "/",
            ".",
            "./",
            "dir\\file.txt",
            "C:/Windows/System32",
            "C:42",
            "foo:stream",
            "src/main.rs:",
            "src/main.rs:10-",
            "src/main.rs:10:20:30",
            "src//main.rs",
            "skills//",
            "././AGENTS.md",
            "   ",
            "",
        ] {
            let mut on_concept = valid_payload(&[Some(2); 14]);
            on_concept["concepts"][0]["evidencePaths"] = serde_json::json!([bad_path]);
            assert!(
                validate_and_score(&serde_json::to_string(&on_concept).unwrap(), &rubric).is_err(),
                "expected concept evidencePath {bad_path:?} to be rejected"
            );

            let mut on_rec = valid_payload(&[Some(2); 14]);
            on_rec["recommendations"][0]["evidencePaths"] = serde_json::json!([bad_path]);
            assert!(
                validate_and_score(&serde_json::to_string(&on_rec).unwrap(), &rubric).is_err(),
                "expected rec evidencePath {bad_path:?} to be rejected"
            );
        }

        // Control chars and bidi override
        let mut nul_summary = valid_payload(&[Some(2); 14]);
        nul_summary["summary"] = serde_json::json!("hello\u{0000}world");
        assert!(
            validate_and_score(&serde_json::to_string(&nul_summary).unwrap(), &rubric).is_err()
        );

        let mut newline_title = valid_payload(&[Some(2); 14]);
        newline_title["recommendations"][0]["title"] = serde_json::json!("Line 1\nLine 2");
        assert!(
            validate_and_score(&serde_json::to_string(&newline_title).unwrap(), &rubric).is_err()
        );

        let mut bidi_rationale = valid_payload(&[Some(2); 14]);
        bidi_rationale["concepts"][0]["rationale"] = serde_json::json!("safe\u{202E}spoof");
        assert!(
            validate_and_score(&serde_json::to_string(&bidi_rationale).unwrap(), &rubric).is_err()
        );
    }

    #[test]
    fn validate_and_score_bounds_overlong_prose_without_rejecting_analysis() {
        let rubric = test_rubric();
        let fields = [
            ("/summary", 1000),
            ("/concepts/0/rationale", 1000),
            ("/concepts/0/nextStep", 500),
            ("/recommendations/0/title", 160),
            ("/recommendations/0/summary", 600),
            ("/recommendations/0/proposedImprovement", 1500),
            ("/recommendations/0/expectedBenefit", 400),
            ("/recommendations/0/verificationHint", 400),
        ];
        for (field, limit) in fields {
            let mut payload = valid_payload(&[Some(2); 14]);
            // The cutoff falls inside the final word, not at its boundary.
            let prefix = "\u{00e9}".repeat(limit - 3);
            *payload.pointer_mut(field).unwrap() = serde_json::json!(format!("{prefix} word"));
            let (output, coverage, score) =
                validate_and_score(&payload.to_string(), &rubric).unwrap();
            assert_eq!(coverage, 14);
            assert_eq!(score, Some(50));
            let output = serde_json::to_value(output).unwrap();
            assert_eq!(
                output.pointer(field).unwrap(),
                &serde_json::json!(prefix),
                "{field}"
            );

            // A long unbroken word must still fit without cutting UTF-8.
            *payload.pointer_mut(field).unwrap() = serde_json::json!("\u{00e9}".repeat(limit + 1));
            let (output, _, _) = validate_and_score(&payload.to_string(), &rubric).unwrap();
            let output = serde_json::to_value(output).unwrap();
            assert_eq!(
                output.pointer(field).unwrap(),
                &serde_json::json!("\u{00e9}".repeat(limit)),
                "{field}"
            );

            // Full input must be validated even when the invalid character
            // would be omitted by truncation.
            for forbidden in ['\u{0000}', '\u{202E}'] {
                *payload.pointer_mut(field).unwrap() =
                    serde_json::json!(format!("{}{forbidden}", "x".repeat(limit + 1)));
                assert!(
                    validate_and_score(&payload.to_string(), &rubric).is_err(),
                    "{field}"
                );
            }
        }
    }

    #[test]
    fn validate_and_score_preserves_longer_valid_rationale_and_nonempty_text() {
        let rubric = test_rubric();
        let mut payload = valid_payload(&[Some(2); 14]);
        let rationale = "x".repeat(700);
        payload["concepts"][0]["rationale"] = serde_json::json!(rationale);
        payload["summary"] = serde_json::json!(format!("{}Valid summary", " ".repeat(1001)));
        payload["concepts"][0]["nextStep"] = serde_json::json!(" ".repeat(501));
        let (output, _, _) = validate_and_score(&payload.to_string(), &rubric).unwrap();
        assert_eq!(output.concepts[0].rationale, rationale);
        assert_eq!(output.summary, "Valid summary");
        assert_eq!(output.concepts[0].next_step, None);
    }

    #[test]
    fn validate_and_score_caps_deduplicated_evidence_paths_but_checks_every_entry() {
        let rubric = test_rubric();
        for field in [
            "/concepts/0/evidencePaths",
            "/recommendations/0/evidencePaths",
        ] {
            let mut payload = valid_payload(&[Some(2); 14]);
            let paths = serde_json::json!([
                "a.md",
                "./a.md:42",
                "b.md",
                "c.md",
                "d.md",
                "e.md",
                "f.md",
                "g.md",
                "h.md",
                "i.md",
                "j.md"
            ]);
            *payload.pointer_mut(field).unwrap() = paths.clone();
            let (output, coverage, score) =
                validate_and_score(&payload.to_string(), &rubric).unwrap();
            assert_eq!((coverage, score), (14, Some(50)));
            let output = serde_json::to_value(output).unwrap();
            assert_eq!(
                output.pointer(field).unwrap(),
                &serde_json::json!([
                    "a.md", "b.md", "c.md", "d.md", "e.md", "f.md", "g.md", "h.md"
                ])
            );

            // A bad entry beyond the retained limit must still fail validation.
            for bad_path in [
                "../secrets".to_string(),
                "x".repeat(513),
                "a.md\u{202E}".to_string(),
            ] {
                let mut invalid = paths.clone();
                invalid
                    .as_array_mut()
                    .unwrap()
                    .push(serde_json::json!(bad_path));
                *payload.pointer_mut(field).unwrap() = invalid;
                assert!(
                    validate_and_score(&payload.to_string(), &rubric).is_err(),
                    "{field}"
                );
            }
        }
    }

    #[test]
    fn validate_and_score_normalizes_benign_evidence_paths_and_deduplicates() {
        let rubric = test_rubric();
        let mut payload = valid_payload(&[Some(3); 14]);
        payload["concepts"][0]["evidencePaths"] = serde_json::json!([
            "skills/",
            "./skills",
            "docs/adr/",
            "./AGENTS.md",
            "AGENTS.md:42",
            "crates/orkworksd/src/main.rs:10-25",
            "crates/orkworksd/src/main.rs:10:5",
        ]);
        payload["recommendations"][0]["evidencePaths"] = serde_json::json!([
            " skills/ ",
            "docs/agents/index.md:12-30",
            "docs/agents/index.md",
        ]);

        let (output, coverage, score) =
            validate_and_score(&serde_json::to_string(&payload).unwrap(), &rubric)
                .expect("benign directory, ./, and line-citation paths should normalize cleanly");
        assert_eq!(coverage, 14);
        assert_eq!(score, Some(75));
        assert_eq!(
            output.concepts[0].evidence_paths,
            vec![
                "skills",
                "docs/adr",
                "AGENTS.md",
                "crates/orkworksd/src/main.rs",
            ]
        );
        assert_eq!(
            output.recommendations[0].evidence_paths,
            vec!["skills", "docs/agents/index.md"]
        );
    }

    #[test]
    fn brain_analysis_store_retains_newest_50_snapshots_atomically_and_preserves_on_run_update() {
        let dir = tempfile::tempdir().unwrap();
        let store = BrainAnalysisStore::open(dir.path());

        let initial = store.load().unwrap();
        assert!(initial.snapshots.is_empty());
        assert!(initial.current_run.is_none());

        for i in 1..=55 {
            store.append_snapshot(make_snapshot(i)).unwrap();
        }

        let loaded = store.load().unwrap();
        assert_eq!(loaded.snapshots.len(), MAX_BRAIN_ANALYSIS_SNAPSHOTS);
        assert_eq!(loaded.snapshots.first().unwrap().id, "snap-006");
        assert_eq!(loaded.snapshots.last().unwrap().id, "snap-055");
        assert_eq!(loaded.latest_snapshot().unwrap().id, "snap-055");
        assert_eq!(loaded.previous_snapshot().unwrap().id, "snap-054");

        // Saving a failed run preserves existing snapshots
        let failed_run = BrainAnalysisRunRecord {
            id: "run-56".into(),
            state: BrainAnalysisRunState::Failed,
            is_manual: true,
            provider: "codex".into(),
            model: "gpt-5.4".into(),
            reasoning_effort: Some("medium".into()),
            started_at: "2026-12-06T01:00:00Z".into(),
            completed_at: Some("2026-12-06T01:00:10Z".into()),
            error: Some("Invalid JSON output".into()),
            blocked_reason: None,
            snapshot_id: None,
            focus_concept_id: None,
            focus_snapshot_id: None,
            outcome_note: None,
            published_recommendation_ids: Vec::new(),
        };
        store.save_run(failed_run.clone()).unwrap();

        let reloaded = store.load().unwrap();
        assert_eq!(reloaded.current_run.as_ref(), Some(&failed_run));
        assert_eq!(reloaded.snapshots.len(), 50);
        assert_eq!(reloaded.latest_snapshot().unwrap().id, "snap-055");

        // Ensure atomic write left only brain-analysis.json and no stray temp files
        let entries: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec!["brain-analysis.json".to_string()]);
    }

    #[test]
    fn background_usage_store_enforces_daily_cap_and_resets_next_day() {
        let dir = tempfile::tempdir().unwrap();
        let usage = BackgroundUsageStore::open(dir.path());

        assert!(usage.can_run_background("2026-12-06", 4).unwrap());
        for expected in 1..=4 {
            assert_eq!(usage.record_background_run("2026-12-06").unwrap(), expected);
        }
        assert!(!usage.can_run_background("2026-12-06", 4).unwrap());

        // Next UTC day resets counter cleanly
        assert!(usage.can_run_background("2026-12-07", 4).unwrap());
        assert_eq!(usage.record_background_run("2026-12-07").unwrap(), 1);
        assert!(usage.can_run_background("2026-12-07", 4).unwrap());
    }

    #[test]
    fn background_usage_store_atomic_reserve_enforces_cap_under_contention_and_file_lock() {
        use std::sync::{Arc, Barrier};

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();

        // 1. High concurrency across 12 threads racing for 4 slots must admit strictly 4.
        let barrier = Arc::new(Barrier::new(12));
        let mut handles = Vec::with_capacity(12);
        for _ in 0..12 {
            let root = root.clone();
            let barrier = barrier.clone();
            handles.push(std::thread::spawn(move || {
                barrier.wait();
                BackgroundUsageStore::open(&root)
                    .try_reserve_background_run("2026-12-06", 4)
                    .unwrap()
            }));
        }
        let admitted: usize = handles
            .into_iter()
            .map(|h| usize::from(h.join().unwrap()))
            .sum();
        assert_eq!(
            admitted, 4,
            "atomic reservation must never exceed daily cap under contention"
        );
        let usage = BackgroundUsageStore::open(&root);
        assert_eq!(usage.count_for_day("2026-12-06").unwrap(), 4);
        assert!(!usage.try_reserve_background_run("2026-12-06", 4).unwrap());

        // 2. Release rolls back one slot cleanly so a subsequent reservation succeeds.
        usage.release_background_run("2026-12-06").unwrap();
        assert_eq!(usage.count_for_day("2026-12-06").unwrap(), 3);
        assert!(usage.try_reserve_background_run("2026-12-06", 4).unwrap());
        assert_eq!(usage.count_for_day("2026-12-06").unwrap(), 4);

        // 3. Cross-process file lock on brain-analysis-usage.lock serializes access.
        let lock_file = fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(root.join(BACKGROUND_USAGE_LOCK_FILENAME))
            .unwrap();
        fs2::FileExt::lock_exclusive(&lock_file).unwrap();

        let (tx, rx) = std::sync::mpsc::channel();
        let root_for_waiter = root.clone();
        let waiter = std::thread::spawn(move || {
            let reserved = BackgroundUsageStore::open(&root_for_waiter)
                .try_reserve_background_run("2026-12-07", 4)
                .unwrap();
            let _ = tx.send(reserved);
        });

        assert!(
            rx.recv_timeout(std::time::Duration::from_millis(80))
                .is_err(),
            "try_reserve_background_run must wait for the cross-process file lock"
        );
        fs2::FileExt::unlock(&lock_file).unwrap();
        drop(lock_file);

        assert_eq!(
            rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap(),
            true
        );
        waiter.join().unwrap();
        assert_eq!(usage.count_for_day("2026-12-07").unwrap(), 1);
    }

    #[test]
    fn validate_focused_output_accepts_single_recommendation_and_null_recommendation() {
        let rubric = test_rubric();
        let with_rec = serde_json::json!({
            "summary": "README Compose command still diverges from CI.",
            "recommendation": {
                "title": "Align README Compose quick start with CI",
                "summary": "Update README Compose instructions to match CI.",
                "proposedImprovement": "Replace the stale Compose command in README.md with the CI-verified command.",
                "expectedBenefit": "Agents and developers run the maintained Compose path on first try.",
                "targetSurface": "documentation",
                "priority": "medium",
                "conceptIds": ["verification", "context-discovery"],
                "evidencePaths": ["./README.md:12-20", "AGENTS.md"],
                "verificationHint": "Run pnpm --dir docs docs:check"
            }
        })
        .to_string();

        let parsed = validate_focused_output(&with_rec, &rubric, "context-discovery").unwrap();
        assert_eq!(
            parsed.summary,
            "README Compose command still diverges from CI."
        );
        let rec = parsed.recommendation.expect("recommendation present");
        assert_eq!(rec.concept_ids, vec!["context-discovery", "verification"]);
        assert_eq!(rec.evidence_paths, vec!["README.md", "AGENTS.md"]);

        let resolved = serde_json::json!({
            "summary": "The README already links directly to the CI Compose command.",
            "recommendation": null
        })
        .to_string();
        let parsed_none = validate_focused_output(&resolved, &rubric, "context-discovery").unwrap();
        assert!(parsed_none.recommendation.is_none());
        assert_eq!(
            parsed_none.summary,
            "The README already links directly to the CI Compose command."
        );
    }

    #[test]
    fn validate_focused_output_rejects_unfocused_or_unsafe_recommendation() {
        let rubric = test_rubric();
        let wrong_concept = serde_json::json!({
            "summary": "Unrelated recommendation.",
            "recommendation": {
                "title": "Improve observability",
                "summary": "Add logs.",
                "proposedImprovement": "Add structured logs.",
                "expectedBenefit": "Better traces.",
                "targetSurface": "tooling",
                "priority": "low",
                "conceptIds": ["observability"],
                "evidencePaths": ["AGENTS.md"],
                "verificationHint": null
            }
        })
        .to_string();
        let err =
            validate_focused_output(&wrong_concept, &rubric, "context-discovery").unwrap_err();
        assert!(err.contains("context-discovery"), "unexpected error: {err}");

        let unsafe_path = serde_json::json!({
            "summary": "Unsafe path.",
            "recommendation": {
                "title": "Fix README",
                "summary": "Fix it.",
                "proposedImprovement": "Update README.",
                "expectedBenefit": "Clear docs.",
                "targetSurface": "documentation",
                "priority": "low",
                "conceptIds": ["context-discovery"],
                "evidencePaths": ["../secret.txt"],
                "verificationHint": null
            }
        })
        .to_string();
        assert!(validate_focused_output(&unsafe_path, &rubric, "context-discovery").is_err());
    }

    #[test]
    fn validate_focused_output_bounds_overlong_prose_and_evidence_paths() {
        let rubric = test_rubric();
        let summary_prefix = "s".repeat(MAX_SUMMARY_CHARS - 3);
        let title_prefix = "t".repeat(MAX_TITLE_CHARS - 3);
        let payload = serde_json::json!({
            "summary": format!("{summary_prefix} word"),
            "recommendation": {
                "title": format!("{title_prefix} word"),
                "summary": "a".repeat(MAX_REC_SUMMARY_CHARS + 5),
                "proposedImprovement": "b".repeat(MAX_PROPOSED_IMPROVEMENT_CHARS + 5),
                "expectedBenefit": "c".repeat(MAX_EXPECTED_BENEFIT_CHARS + 5),
                "targetSurface": "documentation",
                "priority": "medium",
                "conceptIds": ["context-discovery"],
                "evidencePaths": [
                    "a.md", "./a.md:10", "b.md", "c.md", "d.md",
                    "e.md", "f.md", "g.md", "h.md", "i.md"
                ],
                "verificationHint": "d".repeat(MAX_VERIFICATION_HINT_CHARS + 5)
            }
        })
        .to_string();

        let parsed = validate_focused_output(&payload, &rubric, "context-discovery").unwrap();
        assert_eq!(parsed.summary, summary_prefix);
        let rec = parsed.recommendation.expect("recommendation present");
        assert_eq!(rec.title, title_prefix);
        assert_eq!(rec.summary.chars().count(), MAX_REC_SUMMARY_CHARS);
        assert_eq!(
            rec.proposed_improvement.chars().count(),
            MAX_PROPOSED_IMPROVEMENT_CHARS
        );
        assert_eq!(
            rec.expected_benefit.chars().count(),
            MAX_EXPECTED_BENEFIT_CHARS
        );
        assert_eq!(
            rec.verification_hint.as_deref().map(|s| s.chars().count()),
            Some(MAX_VERIFICATION_HINT_CHARS)
        );
        assert_eq!(
            rec.evidence_paths,
            vec!["a.md", "b.md", "c.md", "d.md", "e.md", "f.md", "g.md", "h.md"]
        );
    }

    #[test]
    fn run_record_deserializes_legacy_json_and_round_trips_focused_fields() {
        let legacy_json = serde_json::json!({
            "id": "brain-run-legacy",
            "state": "succeeded",
            "isManual": true,
            "provider": "codex",
            "model": "gpt-5.4",
            "startedAt": "2026-12-06T08:00:00Z",
            "completedAt": "2026-12-06T08:01:00Z",
            "snapshotId": "snap-1"
        })
        .to_string();
        let legacy: BrainAnalysisRunRecord = serde_json::from_str(&legacy_json).unwrap();
        assert!(legacy.focus_concept_id.is_none());
        assert!(legacy.focus_snapshot_id.is_none());
        assert!(legacy.outcome_note.is_none());
        assert!(legacy.published_recommendation_ids.is_empty());

        let focused = BrainAnalysisRunRecord {
            focus_concept_id: Some("context-discovery".into()),
            focus_snapshot_id: Some("snap-1".into()),
            outcome_note: Some("Already addressed.".into()),
            published_recommendation_ids: vec!["rec-1".into()],
            ..legacy
        };
        let round_tripped: BrainAnalysisRunRecord =
            serde_json::from_str(&serde_json::to_string(&focused).unwrap()).unwrap();
        assert_eq!(round_tripped, focused);
    }
}
