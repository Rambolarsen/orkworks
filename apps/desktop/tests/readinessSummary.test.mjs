import { fileURLToPath } from 'node:url';
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {build} from 'esbuild';
import {createElement} from 'react';
import {renderToStaticMarkup} from 'react-dom/server';
const require=createRequire(import.meta.url);
const result=await build({entryPoints:[fileURLToPath(new URL('../src/components/ReadinessSummary.tsx',import.meta.url))],bundle:true,write:false,platform:'node',format:'cjs',packages:'external'});
const module={exports:{}};new Function('require','module','exports',result.outputFiles[0].text)(require,module,module.exports);const Summary=module.exports.default;
const row={conceptId:'verification',maturity:3,confidence:'medium',repositoryFactHashes:['a'.repeat(64)],rubricPageId:'playbooks/rubric.md',rationale:'Documented checks',limits:['Runtime behavior remains unverified'],nextTransition:'Retained failure evidence',unassessedReason:null};
const snapshot=(id,score)=>({id,startedAt:'2026-10-25T00:00:00.000Z',completedAt:'2026-10-25T00:00:00.000Z',redacted:false,data:{coverage:14,rawTotal:42,overallScore:score,comparisonFingerprint:'same',summary:'Observed readiness',concepts:[row],git:{headOid:'abc123',dirty:true},repositoryEvidence:[{path:'README.md',sha256:'a'.repeat(64),excerpt:'A saved excerpt',observedAt:'now'}],knowledgeEvidence:[],inferenceIdentity:{selection:{provider:'codex',model:'selected'}},knowledgeIdentity:{version:'brain-2'}}});
test('unverified history warns before prose and refuses missing presentation metadata',()=>{
 const saved={...snapshot('new',75),improvementVersion:3,protocolVersion:3,verificationStatus:'unverified'};
 saved.data.summary='Tests passed.';
 const html=renderToStaticMarkup(createElement(Summary,{snapshot:saved,freshness:'unknown'}));
 const warning='Checks remain unverified. Run the proposed validation before relying on it.';
 assert.ok(html.indexOf(warning)>=0&&html.indexOf(warning)<html.indexOf('Tests passed.'));
 delete saved.verificationStatus;
 const unsupported=renderToStaticMarkup(createElement(Summary,{snapshot:saved,freshness:'unknown'}));
 assert.match(unsupported,/updated advice protocol/);assert.doesNotMatch(unsupported,/Tests passed/);
});
test('summary shows overall score, comparable delta, individual evidence and historical provenance',()=>{
 const html=renderToStaticMarkup(createElement(Summary,{snapshot:snapshot('new',75),baseline:snapshot('old',50),freshness:'changed'}));
 assert.match(html,/75/);assert.match(html,/25/);assert.match(html,/Verification/);assert.match(html,/3.*4/);assert.match(html,/medium confidence/);assert.match(html,/A saved excerpt/);assert.match(html,/Changes since assessment/);assert.match(html,/uncommitted changes/);
});
test('partial and redacted snapshots cannot display an overall number',()=>{
 const partial=snapshot('partial',null);partial.data.coverage=13;partial.data.rawTotal=null;
 assert.match(renderToStaticMarkup(createElement(Summary,{snapshot:partial,freshness:'current'})),/13.*14 areas assessed/);
 const redacted={...partial,redacted:true,data:null};const html=renderToStaticMarkup(createElement(Summary,{snapshot:redacted,freshness:'redacted'}));assert.match(html,/redacted/);assert.doesNotMatch(html,/Documented checks|75/);
});

test('identical assessed inputs are labeled as model variability rather than repository progress',()=>{
 const current=snapshot('new',75),baseline=snapshot('old',50);current.data.inputFingerprint='a'.repeat(64);baseline.data.inputFingerprint='a'.repeat(64);
 const html=renderToStaticMarkup(createElement(Summary,{snapshot:current,baseline,freshness:'current'}));assert.match(html,/Same assessed inputs/);assert.match(html,/model variability/);
});


test('next improvement needs and their limits are visible outside collapsed details',()=>{
 const html=renderToStaticMarkup(createElement(Summary,{snapshot:snapshot('new',75),freshness:'current'}));
 const visible=html.replace(/<details[\s\S]*?<\/details>/g,'');
 assert.match(visible,/What to improve next/);
 assert.match(visible,/Retained failure evidence/);
 assert.match(visible,/Runtime behavior remains unverified/);
});
test('Luna medium qualification failure is visible beside a historical score',()=>{
 const saved=snapshot('saved',46);saved.data.inferenceIdentity.selection={provider:'codex',model:'gpt-6-luna',reasoningEffort:'medium'};
 const html=renderToStaticMarkup(createElement(Summary,{snapshot:saved,freshness:'changed'}));
 assert.match(html,/failed.*readiness qualification/i);assert.match(html,/46/);
});


test('unassessed priority areas explain the missing evidence beside the score',()=>{
 const saved=snapshot('partial',null);saved.data.concepts=[{...row,maturity:null,confidence:null,unassessedReason:'The supplied excerpts do not establish this capability.'}];saved.data.coverage=0;saved.data.rawTotal=null;
 const html=renderToStaticMarkup(createElement(Summary,{snapshot:saved,freshness:'current'}));
 const visible=html.replace(/<details[\s\S]*?<\/details>/g,'');
 assert.match(visible,/Not assessed/);assert.match(visible,/do not establish this capability/);
});


test('individual score details show only cited evidence and suppress incompatible deltas', () => {
 const current = snapshot('new', 75), baseline = snapshot('old', 50);
 current.data.repositoryEvidence = [
  { factId: 'a'.repeat(64), path: 'README.md', excerpt: 'Cited excerpt', observedAt: 'now' },
  { factId: 'b'.repeat(64), path: 'other.md', excerpt: 'Unrelated excerpt', observedAt: 'now' },
 ];
 baseline.data.comparisonFingerprint = 'different';
 baseline.data.concepts = [{ ...row, maturity: 1, confidence: 'low' }];
 const html = renderToStaticMarkup(createElement(Summary, { snapshot: current, baseline, freshness: 'current' }));
 const area = html.match(/<details class="readiness-area">([\s\S]*?)<\/details>/)[1];
 assert.match(area, /Cited excerpt/);
 assert.doesNotMatch(area, /Unrelated excerpt|<span>\+2<\/span>/);
 assert.match(area, /previously low/);
 assert.match(html, /Assessment conditions changed/);
});


test('budget-limited evidence is visible beside the saved score',()=>{
 const value=snapshot('limited',75);
 value.data.inputManifest={collector:{collectorVersion:4,preferredFileIds:[0,1],requestedFileIds:[1],selectionOmissions:[{id:0,reason:'evidence_limit'}]}};
 const html=renderToStaticMarkup(createElement(Summary,{snapshot:value,freshness:'current'}));
 assert.match(html,/1 evidence selection did not fit/);
 assert.match(html,/Unread evidence remains unknown/);
});

test('area links use only exact accessible references from the loaded lifecycle', () => {
 const saved = snapshot('e1426ee7-55aa-4e7b-8811-d20b8be42473', 75);
 Object.assign(saved.data, {workspacePath:'/repo',rubricDigest:'a'.repeat(64)});
 const reference = {snapshotId:saved.id,rubricDigest:saved.data.rubricDigest,conceptIds:['verification']};
 const rec = (id,title,overrides={})=>({id,title,workspaceId:'/repo',assessment:{readinessReference:reference},...overrides});
 const items = [
   rec('match','Exact verification improvement'),
   rec('old','Old assessment',{assessment:{readinessReference:{...reference,snapshotId:'e1426ee7-55aa-4e7b-8811-d20b8be42474'}}}),
   rec('wrong-rubric','Wrong rubric',{assessment:{readinessReference:{...reference,rubricDigest:'b'.repeat(64)}}}),
   rec('wrong-area','Wrong capability',{assessment:{readinessReference:{...reference,conceptIds:['observability']}}}),
   rec('other-workspace','Other workspace',{workspaceId:'/other'}),
   rec('redacted','Redacted recommendation',{assessment:{readinessReference:reference,accessRedacted:true}}),
   rec('malformed','Malformed recommendation',{assessment:{readinessReference:{...reference,conceptIds:['verification','verification']}}}),
   rec('unsupported','Unsupported recommendation',{producerVersion:999}),
   rec('unrelated','No readiness reference',{assessment:undefined}),
 ];
 const renderLinks = items=>renderToStaticMarkup(createElement(Summary,{snapshot:saved,freshness:'unknown',recommendationLinks:{items,viewLabel:'To review',onOpen:()=>{}}}));
 const html=renderLinks(items);
 assert.match(html,/1 linked recommendation in To review/);
 assert.match(html,/Exact verification improvement/);
 assert.doesNotMatch(html,/Old assessment|Wrong rubric|Wrong capability|Other workspace|Redacted recommendation|Malformed recommendation|Unsupported recommendation|No readiness reference/);
 assert.match(html,/Currentness could not be verified/);
 const historical = {...saved,id:'e1426ee7-55aa-4e7b-8811-d20b8be42474'};
 const oldHtml=renderToStaticMarkup(createElement(Summary,{snapshot:historical,freshness:'unknown',recommendationLinks:{items,viewLabel:'History',onOpen:()=>{}}}));
 assert.match(oldHtml,/Old assessment/); assert.doesNotMatch(oldHtml,/Exact verification improvement/);
 const unverified = renderLinks([rec('unverified','Unverified candidate',{producerVersion:3,protocolVersion:3,verificationStatus:'unverified'})]);
 assert.ok(unverified.indexOf('Checks remain unverified')>=0 && unverified.indexOf('Checks remain unverified')<unverified.indexOf('Unverified candidate'));
 assert.match(renderLinks([]),/0 linked recommendations in To review/);
 assert.match(renderLinks(null),/Linked recommendations unavailable/);
 assert.doesNotMatch(renderLinks(null),/0 linked recommendations/);
 const redacted={...saved,redacted:true,data:null};
 const hidden=renderToStaticMarkup(createElement(Summary,{snapshot:redacted,freshness:'redacted',recommendationLinks:{items,viewLabel:'To review',onOpen:()=>{}}}));
 assert.doesNotMatch(hidden,/Exact verification improvement|linked recommendation in/);
});
