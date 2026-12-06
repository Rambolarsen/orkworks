import { adviceIsSupported, isUnverifiedAdvice, requireSupportedAdvice, type AdviceMetadata } from './advice.ts';
import type { ReadinessReference, WorkflowRecommendation } from './api.ts';
// Renderer contract, independent of Electron and Rust types.
export const conceptIds = ['context-discovery','progressive-disclosure','instruction-scoping','architecture-awareness','domain-knowledge','environment-reproducibility','tool-accessibility','task-decomposition','verification','observability','change-safety','feedback-loops','durable-memory','human-oversight'] as const;
export interface ReadinessRow {
  conceptId: string;
  maturity: number | null;
  confidence: 'low' | 'medium' | 'high' | null;
  repositoryFactHashes: string[];
  rubricPageId: string;
  rationale: string;
  limits: string[];
  nextTransition: string;
  unassessedReason: string | null;
}

export interface ReadinessData {
  workspacePath: string;
  inputFingerprint: string;
  comparisonFingerprint: string;
  git: {
    headOid: string | null;
    dirty: boolean | null;
  };
  inferenceIdentity: {
    selection?: {
      provider: string;
      model: string;
      reasoningEffort?: string;
    };
    custom?: unknown;
    native?: {
      profile?: string;
    } | null;
  };
  knowledgeIdentity: {
    version?: string;
    bundle_sha256?: string;
  };
  rubricDigest: string;
  inputManifest?: { purpose?: string; collector: {
    collectorVersion?: number;
    version?: number;
    manifest?: { purpose?: string };
    purpose?: string;
    preferredFileIds?: number[];
    requestedFileIds?: number[];
    selectionOmissions?: {id: number; reason: 'evidence_limit'}[];
  }};
  versions?: {
    purpose?: string;
    schema?: number;
    text?: number;
    prompt?: string;
    collector?: number;
    discoverySchema?: number;
    finalSchema?: number;
    scoring?: number;
  };
  summary: string;
  concepts: ReadinessRow[];
  coverage: number;
  rawTotal: number | null;
  overallScore: number | null;
  repositoryEvidence: {
    factId: string;
    path: string;
    sha256: string;
    excerpt: string;
    observedAt: string;
  }[];
  knowledgeEvidence: {
    pageId: string;
    title: string;
    status: string;
    bundleVersion: string;
    sha256: string;
    excerpt: string;
  }[];
}

export interface ReadinessSnapshot extends AdviceMetadata {
  improvementVersion?: 3;
  id: string;
  startedAt: string;
  completedAt: string;
  redacted: boolean;
  data: ReadinessData | null;
}

/** Use only the explicit, bounded provenance already published by the sidecar. */
export function recommendationReadinessReference(recommendation: WorkflowRecommendation): ReadinessReference | undefined {
  const reference = recommendation.assessment?.readinessReference;
  if (!reference || !adviceIsSupported(recommendation) || recommendation.assessment?.accessRedacted
    || !/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(reference.snapshotId)
    || !/^[0-9a-f]{64}$/.test(reference.rubricDigest)
    || !Array.isArray(reference.conceptIds) || reference.conceptIds.length < 1 || reference.conceptIds.length > 3
    || new Set(reference.conceptIds).size !== reference.conceptIds.length
    || reference.conceptIds.some(id => !(conceptIds as readonly string[]).includes(id))) return undefined;
  return reference;
}

export function readinessReferenceMatchesSnapshot(recommendation: WorkflowRecommendation, snapshot: ReadinessSnapshot): boolean {
  const reference = recommendationReadinessReference(recommendation);
  return Boolean(reference && adviceIsSupported(snapshot) && !snapshot.redacted
    && snapshot.id === reference.snapshotId
    && snapshot.data?.workspacePath === recommendation.workspaceId
    && snapshot.data?.rubricDigest === reference.rubricDigest);
}

export interface ReadinessRun {
  id: string;
  state: 'queued' | 'running' | 'succeeded' | 'failed' | 'interrupted';
  phase: 'collecting_evidence' | 'reading_evidence' | 'scoring_readiness' | null;
  startedAt: string;
  completedAt: string | null;
  errorCode: string | null;
}

export interface ReadinessSuggestionRun {
  id: string;
  state: 'queued' | 'running' | 'succeeded' | 'failed' | 'interrupted';
  phase: 'scoring' | 'suggesting' | 'finished';
  readinessRunId: string | null;
  assessmentId: string | null;
  recommendationId: string | null;
  reasonCode: string | null;
  noProposalReason?: string | null;
}

export interface ReadinessStatus {
  suggestionRun?: ReadinessSuggestionRun | null;
  workspacePath: string | null;
  run: ReadinessRun | null;
  snapshots: ReadinessSnapshot[];
  freshness: 'none' | 'current' | 'changed' | 'unknown' | 'redacted';
  retentionLimit: number;
  reasonCode: string | null;
}

export interface ReadinessAdmission {
  outcome: 'scheduled' | 'already_running' | 'unavailable';
  runId: string | null;
  reasonCode: string | null;
}

function object(value: unknown): Record<string, unknown> {
  if (!value || typeof value !== 'object' || Array.isArray(value)) {
    throw Error('Invalid readiness response');
  }
  return value as Record<string, unknown>;
}

const text = (value: unknown, max: number) => typeof value === 'string' && value.length <= max;
const digest = (value: unknown) => typeof value === 'string' && /^[0-9a-f]{64}$/.test(value);

function validateRow(value: unknown, index: number): number | null {
  const row = object(value);
  if (
    row.conceptId !== conceptIds[index] ||
    !text(row.rationale, 500) || !text(row.nextTransition, 500) ||
    !Array.isArray(row.limits) || row.limits.length > 4 || row.limits.some(x => !text(x, 200)) ||
    !Array.isArray(row.repositoryFactHashes) || row.repositoryFactHashes.length > 8 ||
    row.repositoryFactHashes.some(x => !digest(x)) || !text(row.rubricPageId, 256)
  ) {
    throw Error('Invalid readiness row');
  }

  if (row.maturity === null) {
    if (row.confidence !== null || !text(row.unassessedReason, 500) || !row.unassessedReason) {
      throw Error('Invalid unassessed row');
    }
    return null;
  }
  if (
    !Number.isInteger(row.maturity) || (row.maturity as number) < 0 || (row.maturity as number) > 4 ||
    !['low', 'medium', 'high'].includes(row.confidence as string) ||
    row.unassessedReason !== null || row.repositoryFactHashes.length === 0
  ) {
    throw Error('Invalid readiness rating');
  }
  return row.maturity as number;
}

function validateEvidenceAdmission(value: Record<string, unknown>): void {
  const versions = value.versions as Record<string, unknown> | undefined;
  if (versions?.collector !== 4) return;
  const fail = (): never => { throw Error('Invalid readiness evidence admission'); };
  const manifest = value.inputManifest as {collector?: Record<string, unknown>} | undefined;
  const collector = manifest?.collector;
  if (!collector || collector.collectorVersion !== 4 || collector.purpose !== 'readiness') fail();
  const ids = (value: unknown): number[] => {
    if (!Array.isArray(value) || value.length > 8 || value.some(id=>!Number.isInteger(id)||id<0||id>=512) || new Set(value).size!==value.length) fail();
    return value as number[];
  };
  const preferred = ids(collector!.preferredFileIds ?? []);
  const admitted = ids(collector!.requestedFileIds);
  const omissions = collector!.selectionOmissions ?? [];
  if (!Array.isArray(omissions) || omissions.length > 8) fail();
  const omitted: number[] = [];
  for (const item of omissions as Record<string, unknown>[]) {
    if (!item || typeof item!=='object' || Object.keys(item).sort().join(',')!=='id,reason' || item.reason!=='evidence_limit' || !preferred.includes(item.id as number)) fail();
    omitted.push(item.id as number);
  }
  if (new Set(omitted).size!==omitted.length || JSON.stringify(preferred.filter(id=>!omitted.includes(id)))!==JSON.stringify(admitted)) fail();
}

function validateData(value: unknown): void {
  const data = object(value);
  validateEvidenceAdmission(data);
  if (
    !digest(data.comparisonFingerprint) || !digest(data.inputFingerprint) || !text(data.summary, 1000) ||
    !Array.isArray(data.concepts) || data.concepts.length !== 14 ||
    !Array.isArray(data.repositoryEvidence) || data.repositoryEvidence.length > 32 ||
    !Array.isArray(data.knowledgeEvidence) || data.knowledgeEvidence.length > 14
  ) {
    throw Error('Invalid readiness details');
  }

  let coverage = 0;
  let total = 0;
  data.concepts.forEach((item, index) => {
    const maturity = validateRow(item, index);
    if (maturity !== null) {
      coverage++;
      total += maturity;
    }
  });
  if (
    data.coverage !== coverage || data.rawTotal !== (coverage === 14 ? total : null) ||
    data.overallScore !== (coverage === 14 ? Math.floor((100 * total + 28) / 56) : null)
  ) {
    throw Error('Invalid readiness totals');
  }

  for (const item of data.repositoryEvidence) {
    const fact = object(item);
    if (
      !digest(fact.factId) || !text(fact.path, 512) || !digest(fact.sha256) ||
      !text(fact.excerpt, 4000) || !text(fact.observedAt, 40)
    ) {
      throw Error('Invalid readiness evidence');
    }
  }
  for (const item of data.knowledgeEvidence) {
    const page = object(item);
    if (!text(page.pageId, 256) || !digest(page.sha256) || !text(page.title, 512) || !text(page.excerpt, 4000)) {
      throw Error('Invalid readiness knowledge');
    }
  }
  object(data.inferenceIdentity);
  object(data.knowledgeIdentity);
  const git = object(data.git);
  if (
    !(git.headOid === null || text(git.headOid, 64)) ||
    !(git.dirty === null || typeof git.dirty === 'boolean') || !digest(data.rubricDigest)
  ) {
    throw Error('Invalid readiness provenance');
  }
}

function validateSnapshot(value: unknown, ids: Set<string>): void {
  const snapshot = object(value);
  requireSupportedAdvice(snapshot);
  const data = snapshot.data && typeof snapshot.data === 'object' ? snapshot.data as Record<string, unknown> : undefined;
  const manifest = data?.inputManifest as Record<string, unknown> | undefined;
  const versions = data?.versions as Record<string, unknown> | undefined;
  if ((manifest?.purpose === 'brain-improvement-v3') !== (snapshot.improvementVersion === 3 && !snapshot.redacted)) throw Error('Unsupported unverified history identity');
  if (snapshot.improvementVersion === 3 && !snapshot.redacted) {
    const collector = manifest?.collector as Record<string, unknown> | undefined;
    const ranges = collector?.manifest as Record<string, unknown> | undefined;
    if (collector?.version !== 3 || ranges?.purpose !== 'brain-improvement-v3' || versions?.purpose !== 'brain-improvement-v3'
      || versions?.collector !== 3 || versions?.schema !== 1 || versions?.text !== 3) throw Error('Unsupported unverified history identity');
  }
  if (
    !text(snapshot.id, 128) || ids.has(snapshot.id as string) ||
    !text(snapshot.startedAt, 40) || !text(snapshot.completedAt, 40) || typeof snapshot.redacted !== 'boolean'
  ) {
    throw Error('Invalid readiness snapshot');
  }
  ids.add(snapshot.id as string);
  if (snapshot.redacted) {
    if (snapshot.data !== null) throw Error('Redacted readiness contains source data');
    return;
  }
  validateData(snapshot.data);
}

function validateSuggestionRun(value: unknown): void {
  const run = object(value);
  if (
    !text(run.id, 128) ||
    !['queued', 'running', 'succeeded', 'failed', 'interrupted'].includes(run.state as string) ||
    !['scoring', 'suggesting', 'finished'].includes(run.phase as string) ||
    ![run.readinessRunId, run.assessmentId, run.recommendationId].every(id => id === null || text(id, 128)) ||
    !(run.reasonCode === null || text(run.reasonCode, 128)) ||
    !(run.noProposalReason == null || text(run.noProposalReason, 1000))
  ) {
    throw Error('Invalid readiness suggestion');
  }
}

export function parseReadinessStatus(value: unknown): ReadinessStatus {
  const status = object(value);
  if (
    !(status.workspacePath === null || text(status.workspacePath, 4096)) ||
    !Array.isArray(status.snapshots) || status.snapshots.length > 100 || status.retentionLimit !== 100 ||
    !['none', 'current', 'changed', 'unknown', 'redacted'].includes(status.freshness as string) ||
    !(status.reasonCode === null || text(status.reasonCode, 128))
  ) {
    throw Error('Invalid readiness status');
  }
  if (status.suggestionRun != null) validateSuggestionRun(status.suggestionRun);
  const ids = new Set<string>();
  for (const snapshot of status.snapshots) {
    if (isUnverifiedAdvice(snapshot) && status.protocolVersion !== 3) throw Error('Advice protocol upgrade required');
    validateSnapshot(snapshot, ids);
  }

  if (status.run !== null) {
    const run = object(status.run);
    if (
      !text(run.id, 128) || !['queued', 'running', 'succeeded', 'failed', 'interrupted'].includes(run.state as string) ||
      !(run.phase === null || ['collecting_evidence', 'reading_evidence', 'scoring_readiness'].includes(run.phase as string))
    ) {
      throw Error('Invalid readiness progress');
    }
  }
  return status as unknown as ReadinessStatus;
}

export function compareReadiness(current:ReadinessSnapshot,baseline:ReadinessSnapshot|null|undefined):{delta:number|null;reason:string|null}{
 if(!baseline)return{delta:null,reason:'No earlier comparable assessment'};
 if(!current.data||!baseline.data)return{delta:null,reason:'Assessment evidence was redacted'};
 if(current.data.coverage!==14||baseline.data.coverage!==14)return{delta:null,reason:'Partial assessment — no overall comparison'};
 if(current.data.comparisonFingerprint!==baseline.data.comparisonFingerprint)return{delta:null,reason:'Assessment conditions changed'};
 return{delta:current.data.overallScore!-baseline.data.overallScore!,reason:null};
}
export function defaultBaseline(snapshots:ReadinessSnapshot[]):ReadinessSnapshot|undefined{
 const current=snapshots[0];if(!current?.data||current.data.coverage!==14)return undefined;
 return snapshots.slice(1).find(snapshot=>snapshot.data?.coverage===14&&snapshot.data.comparisonFingerprint===current.data!.comparisonFingerprint);
}
export const conceptLabel=(id:string)=>id.split('-').map(word=>word[0].toUpperCase()+word.slice(1)).join(' ');

// Only render fixed local descriptions: persisted codes are not trusted prose.
export function readinessFailureMessage(code:string|null|undefined):string {
 const stages:Record<string,string>={discovery:'Selecting evidence',evidence:'Reading evidence',scoring:'Scoring readiness',publication:'Saving the assessment'};
 const causes:Record<string,string>={
  provider_timeout:'the model request timed out. Retry or check Taskmaster model settings.',
  provider_authentication:'the model provider requires authentication. Check its login.',
  provider_model:'the selected model was unavailable. Check the model ID in Taskmaster settings.',
  provider_unsupported:'the provider does not support the assessment request. Check the coding tool version and Taskmaster settings.',
  provider_request:'the provider rejected the request. Check the model ID and reasoning effort in Taskmaster settings.',
  provider_unavailable:'the model provider could not complete the request. Check its availability.',
  provider_cli_unavailable:'the coding tool executable could not be found. Install a supported command-line version and ensure it is available on PATH.',
  invalid_response:'the model returned an invalid assessment response. No score was saved.',
  invalid_citations:'the model cited evidence outside the supplied assessment context. No score was saved.',
  invalid_prose:'the model response failed assessment text validation. No score was saved.',
  invalid_rating:'the model returned inconsistent ratings or coverage. No score was saved.',
  inputs_changed:'the workspace or assessment inputs changed. Assess again once they are stable.',
  guard_inputs_changed:'the assessment currentness check could not confirm unchanged workspace, settings or initial evidence. No new score was saved.',
  guard_repository_inputs_changed:'the repository evidence could not be revalidated. No new score was saved.',
  guard_observations_inputs_changed:'recent session observations changed or could not be revalidated. No new score was saved.',
  guard_git_inputs_changed:'the Git identity changed. No new score was saved.',
  guard_evaluation_inputs_changed:'the provider or assessment configuration could not be confirmed current. No new score was saved.',
  guard_workspace_inputs_changed:'the workspace identity could not be confirmed current. No new score was saved.',
  guard_identity_inputs_changed:'the assessment identity could not be revalidated. No new score was saved.',
  preference_inputs_changed:'the selected evidence changed during collection. No new score was saved.',
  git_inputs_changed:'the Git identity changed during evidence collection. No new score was saved.',
  identity_inputs_changed:'the system could not refresh the assessment identity after reading evidence. No new score was saved.',
  evidence_unavailable:'the permitted repository evidence could not be read. Check access and exclusions.',
  instruction_coverage_incomplete:'the governing instruction directory could not be completely inspected within the evidence collection limits.',
  instruction_unavailable:'governing instructions could not be safely included in the selected evidence.',
  access_denied:'selected repository evidence is excluded, ignored, or otherwise not permitted.',
  sensitive_content:'selected repository evidence was rejected by the sensitive-content check. No new selected evidence was admitted.',
  not_text:'selected repository evidence did not have a valid UTF-8 text prefix.',
  evidence_limit:'the selected evidence exceeded the assessment allowance. No score was saved.',
  prompt_limit:'the assessment context exceeded its size limit. No score was saved.',
  metadata_unavailable:'assessment history could not be read or saved. Check local storage access.',
 };
 const match=/^(discovery|evidence|scoring|publication)_(.+)$/.exec(code??'');
 if(!match||!Object.hasOwn(causes,match[2]))return 'The assessment could not finish. Try Check agent readiness again.';
 return `${stages[match[1]]}: ${causes[match[2]]}`;
}

// Recovery advice is local, cause-specific text; persisted provider prose is never rendered.
export function readinessFailureRecovery(code: string | null | undefined): string {
 const cause = /^(discovery|evidence|scoring|publication)_(.+)$/.exec(code ?? '')?.[2];
 switch (cause) {
  case 'evidence_limit': return 'The selection exceeded the evidence allowance. Review evidence access and exclusions in Taskmaster settings before retrying.';
  case 'prompt_limit': return 'The assessment context was too large. Review context access and exclusions in Taskmaster settings before retrying.';
  case 'provider_authentication': return 'Sign in to the model provider, then try again.';
  case 'provider_model': case 'provider_request': case 'provider_unsupported': return 'Review the model and coding tool configuration in Taskmaster settings before retrying.';
  case 'provider_cli_unavailable': return 'Install a supported coding tool CLI, make sure its executable is on PATH, and restart OrkWorks before retrying.';
  case 'provider_unavailable': return 'Check Taskmaster provider availability, including whether a CLI-based coding tool is installed and available on PATH, before retrying.';
  case 'provider_timeout': return 'Try again when the model provider is available and analysis is idle.';
  case 'inputs_changed': return 'Assess again once the workspace and settings are stable.';
  case 'guard_inputs_changed': return 'Assess again once the workspace, settings and initial evidence are stable.';
  case 'guard_repository_inputs_changed': return 'Check repository evidence access and wait for file changes to settle before retrying.';
  case 'guard_observations_inputs_changed': return 'Retry when recent session activity has settled.';
  case 'guard_git_inputs_changed': return 'Wait for Git and working-tree changes to settle before retrying.';
  case 'guard_evaluation_inputs_changed': return 'Check Taskmaster provider, model and assessment settings before retrying.';
  case 'guard_workspace_inputs_changed': return 'Retry once the intended workspace is connected and stable.';
  case 'guard_identity_inputs_changed': return 'Retry when assessment inputs are stable.';
  case 'preference_inputs_changed': return 'Wait for repository file changes to settle before retrying.';
  case 'git_inputs_changed': return 'Wait for Git and working-tree changes to settle before retrying.';
  case 'identity_inputs_changed': return 'Check repository access and retry when assessment inputs are stable.';
  case 'evidence_unavailable': return 'Check repository access and excluded paths before retrying.';
  case 'instruction_coverage_incomplete': return 'Review instruction coverage and repository context scope before retrying.';
  case 'instruction_unavailable': return 'Check that governing instructions are accessible and not excluded before retrying.';
  case 'access_denied': return 'Review excluded or ignored paths and repository context permissions before retrying.';
  case 'sensitive_content': return 'Review the permitted context for sensitive content. Keep the protection enabled and narrow context if needed.';
  case 'not_text': return 'Check repository evidence text encoding and context scope before retrying.';
  case 'metadata_unavailable': return 'Check local storage access before retrying.';
  default: return 'Try Check agent readiness again when analysis is idle.';
 }
}

export function readinessQualification(data:ReadinessData):string {
 const selection=data.inferenceIdentity.selection;
 if(selection?.provider==='codex'&&selection.model==='gpt-6-luna'&&selection.reasoningEffort==='medium')return 'This model profile failed retained readiness qualification. These ratings may be unreliable. Consider a qualified profile in Taskmaster settings.';
 const reviewed=selection?.provider==='codex'&&selection.model==='gpt-6.1-sol'&&selection.reasoningEffort==='low'&&data.inferenceIdentity.custom===null&&data.inferenceIdentity.native?.profile==='Codex'&&data.rubricDigest==='9f2c7c21b0edfa0e96fd806d9bcc50e2dd983dbf3ab2a45cf5395b0e1aea1a5e'&&data.knowledgeIdentity.bundle_sha256==='ac2d1750c76163cad6226eb94ee316cae46788623380589025753adca69fa511'&&data.versions?.discoverySchema===1&&data.versions?.finalSchema===1&&data.versions?.scoring===1;
 if(reviewed&&data.versions?.prompt==='taskmaster-readiness-v2'&&data.versions?.collector===3)return 'This configuration passed the retained readiness fixture qualification. Ratings can vary on unchanged evidence. This does not establish accuracy for every repository.';
 if(reviewed&&data.versions?.prompt==='taskmaster-readiness-v1'&&data.versions?.collector===2)return 'This profile passed the original readiness fixture qualification. That does not establish accuracy for every repository.';
 return 'This model profile and assessment configuration have no retained readiness qualification. Treat ratings as evidence-limited estimates.';
}
export function readinessSuggestionMessage(run:ReadinessSuggestionRun):string {
 if(run.state==='queued'||run.state==='running')return run.phase==='suggesting'?'Finding a next improvement…':'Scoring readiness…';
 if(run.state==='interrupted')return 'Assessment and suggestion was interrupted. Any saved score is retained. Assess again when the workspace and settings are stable.';
 if(run.state==='failed')return 'The combined assessment could not finish. Any saved score is retained. Try again when analysis is idle; review the linked failure details when available.';
 if(run.reasonCode==='active_recommendation')return 'An active Brain recommendation is available below. Complete or dismiss it before requesting another improvement.';
 if(run.reasonCode==='recommendation_created')return 'A grounded improvement is available in Analysis below. Review it before choosing Fix with AI.';
 if(run.reasonCode==='no_proposal')return run.noProposalReason??'No supported change was identified. A low score may reflect missing evidence rather than a confirmed defect.';
 return 'The linked suggestion is no longer available or its inputs have changed. Assess again for a current result.';
}
