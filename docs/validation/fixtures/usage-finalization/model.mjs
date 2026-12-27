// Synthetic single-stream model for #3862. No real capabilities or store inputs.
import { createHash } from 'node:crypto';
import { DatabaseSync } from 'node:sqlite';

// Synthetic milliseconds since the simultaneous terminal and receipt commits.
const replayWindow = 24 * 60 * 60 * 1000;
const rawLifetime = 30 * replayWindow;

const encode = value => Buffer.from(JSON.stringify(value));
const decode = bytes => JSON.parse(Buffer.from(bytes).toString());

export function open(file, actor) {
  const db = new DatabaseSync(file);
  db.exec('PRAGMA journal_mode=DELETE; PRAGMA synchronous=EXTRA;');
  if (actor) {
    db.exec(`
      CREATE TABLE lifecycle (generation INTEGER, deleted INTEGER, fenceUntil INTEGER);
      CREATE TABLE evidence (sequence INTEGER PRIMARY KEY);
      INSERT INTO evidence VALUES (1), (2);
      CREATE TABLE source (identity BLOB, closed INTEGER, high INTEGER, gap INTEGER, revoked INTEGER);
      CREATE TABLE usage_finalizations (
        k BLOB PRIMARY KEY NOT NULL, stream BLOB UNIQUE NOT NULL,
        state BLOB NOT NULL, lastCommit BLOB NOT NULL
      );
    `);
    // Start with accepted sequences 1 and 2.
    db.prepare('INSERT INTO lifecycle VALUES (?,0,0)').run(actor.generation);
    db.prepare('INSERT INTO source VALUES (?,0,2,0,0)').run(encode(actor));
  }
  return db;
}

export function snapshot(db, now = 0) {
  const { generation, deleted, fenceUntil } = db.prepare('SELECT * FROM lifecycle').get();
  const raw = Boolean(db.prepare('SELECT 1 FROM evidence LIMIT 1').get());
  const source = db.prepare('SELECT * FROM source').get();
  const rows = db.prepare('SELECT * FROM usage_finalizations').all();
  const row = rows[0];
  const actor = source ? decode(source.identity) : null;
  if (actor && actor.generation !== generation) throw Error('broken binding');
  if (rows.length > 1 || (row && (!actor || !encode(actor.key).equals(row.k) ||
      !encode(actor.stream).equals(row.stream)))) {
    throw Error('broken binding');
  }
  const state = row ? decode(row.state) : null;
  return {
    generation, deleted: Boolean(deleted), fenceUntil, fenced: now < fenceUntil,
    raw, coverage: raw && now < rawLifetime && state?.[0] === 2 ? state[4] : 'unknown',
    actor, revoked: !source || Boolean(source.revoked), closed: Boolean(source?.closed),
    high: source?.high, gap: Boolean(source?.gap), slots: rows.length, state,
    revision: row ? Number(decode(row.lastCommit).commitSequence) : 0,
  };
}

export function transition(db, step, checkpoint = () => {}) {
  db.exec('BEGIN IMMEDIATE');
  let result;
  try {
    const source = snapshot(db, step.now);
    result = advance(db, source, step);
    checkpoint('before');
    db.exec('COMMIT');
  } catch (error) {
    db.exec('ROLLBACK');
    throw error;
  }
  checkpoint('after');
  return result;
}

// These operations come from the fixture owner, never the simulated producer.
function removeEvidence(db, source, step) {
  // A retry names the old generation. Never extend its fence or clear a successor.
  if (step.generation !== source.generation || source.deleted) return;
  db.exec('DELETE FROM usage_finalizations; DELETE FROM evidence; DELETE FROM source;');
  db.prepare('UPDATE lifecycle SET generation=generation+1, deleted=?, fenceUntil=?')
    .run(Number(step.op === 'delete'), step.now + replayWindow);
}

function advance(db, source, step) {
  const now = step.now ?? 0;
  if (step.op === 'clear' || step.op === 'delete') return removeEvidence(db, source, step);
  if (!source.actor) throw Error('stale binding');
  if (step.op === 'expire' || step.op === 'evict') {
    if (!source.closed) throw Error('not terminal');
    if (step.op === 'evict' || now >= rawLifetime) db.exec('DELETE FROM evidence');
    if (now >= replayWindow) {
      db.exec('DELETE FROM usage_finalizations WHERE NOT EXISTS (SELECT 1 FROM evidence)');
    }
    return;
  }
  const { actor, state, high, closed, revision } = source;
  const { key, stream } = actor;
  // Placeholder digests. Only the finalization revision is modeled.
  function save(next) {
    const link = {
      changeDigest: 'c'.repeat(64), commitSequence: String(revision + 1), storageEpoch: 'd'.repeat(64),
    };
    db.prepare(`INSERT INTO usage_finalizations VALUES (?,?,?,?)
      ON CONFLICT(k) DO UPDATE SET state=excluded.state, lastCommit=excluded.lastCommit`)
      .run(encode(key), encode(stream), encode(next), encode(link));
  }

  // Only the lifecycle driver supplies these steps.
  if (step.op === 'restart') {
    db.exec('UPDATE source SET revoked=1');
    return;
  }
  if (step.op === 'close') {
    if (closed) return source.revoked ? null : state?.[2] ?? null;
    db.exec('UPDATE source SET closed=1');
    if (source.revoked || !state || state[1] < high) return null;
    save([1, state[1], step.nonce, null, null]);
    return step.nonce;
  }
  if (source.revoked || step.actor?.stream !== stream ||
      step.actor.generation !== actor.generation || !encode(key).equals(encode(step.actor.key))) {
    throw Error('stale binding');
  }
  if (step.op === 'event') {
    if (closed) throw Error('closed');
    if (step.sequence <= high) throw Error('invalid sequence');
    db.prepare('INSERT INTO evidence VALUES (?)').run(step.sequence);
    db.prepare('UPDATE source SET high=?, gap=?')
      .run(step.sequence, Number(source.gap || step.sequence !== high + 1));
    return;
  }
  if (step.op === 'declare') {
    if (closed) throw Error('closed');
    if (!Number.isInteger(step.boundary) || step.boundary < 1 || step.boundary > 2147483647) {
      throw Error('invalid boundary');
    }
    if (state && step.boundary !== state[1]) throw Error('conflict');
    if (!state) save([0, step.boundary, null, null, null]);
    return;
  }
  // Eviction permits exact replay only. It cannot justify a new observation.
  if (step.op === 'record' && (now >= replayWindow || (!source.raw && state?.[0] !== 2))) {
    throw Error('expired');
  }
  if (step.op !== 'record' || !closed || !state?.[2]) throw Error('invalid control');
  const claim = validateControl(step.payload, state);
  const digest = createHash('sha256').update('orkworks.usage-finalization-request.v1\n')
    .update(step.payload).digest('hex');
  if (state[0] === 2) {
    if (state[3] !== digest) throw Error('conflict');
    return JSON.stringify([key, stream, state]);
  }
  const incomplete = source.gap || high !== state[1];
  const observation = claim === 'complete' && incomplete ? 'partial' : claim;
  const recorded = [2, state[1], state[2], digest, observation];
  save(recorded);
  return JSON.stringify([key, stream, recorded]);
}

function validateControl(payload, state) {
  if (Buffer.byteLength(payload) > 1024) throw Error('invalid control');
  let control;
  try {
    control = JSON.parse(payload);
  } catch {
    throw Error('invalid control');
  }
  if (!Array.isArray(control) || control.length !== 3) throw Error('invalid control');
  const [boundary, nonce, claim] = control;
  if (boundary !== state[1] || nonce !== state[2] ||
      !['complete', 'interrupted', 'partial', 'unsupported'].includes(claim)) {
    throw Error('invalid control');
  }
  return claim;
}
