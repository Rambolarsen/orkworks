// Synthetic workspace model for #3862. No real capabilities or store inputs.
import { createHash } from 'node:crypto';
import { linkSync, mkdtempSync, readFileSync, rmSync, statSync, unlinkSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';

// Synthetic milliseconds. The fixture records the receipt at terminal time.
const replayWindow = 24 * 60 * 60 * 1000;
const rawLifetime = 30 * replayWindow;

const encode = value => Buffer.from(JSON.stringify(value));
const decode = bytes => JSON.parse(Buffer.from(bytes).toString());

// Keep the shared lock until the workspace connection itself is closed.
export function withWorkspace(file, action, actor) {
  return withGuard(file, 'shared', () => {
    if (!actor) statSync(file);
    const db = connect(file);
    try {
      if (actor) {
        schema(db);
        db.prepare('INSERT INTO lifecycle VALUES (?,0,0)').run(actor.generation);
        provision(db, actor, 1);
      }
      return action(db);
    } finally {
      db.close();
    }
  });
}

function connect(file) {
  const db = new DatabaseSync(file);
  db.exec('PRAGMA journal_mode=DELETE; PRAGMA synchronous=EXTRA;');
  return db;
}

function schema(db) {
  db.exec(`
    CREATE TABLE lifecycle (generation INTEGER, deleted INTEGER, fenceUntil INTEGER);
    CREATE TABLE evidence (stream BLOB, sequence INTEGER, PRIMARY KEY(stream, sequence));
    CREATE TABLE source (
      stream BLOB PRIMARY KEY, assignment INTEGER NOT NULL, identity BLOB NOT NULL,
      closedAt INTEGER, high INTEGER, gap INTEGER, revoked INTEGER
    );
    CREATE TABLE usage_finalizations (
      k BLOB PRIMARY KEY NOT NULL, stream BLOB UNIQUE NOT NULL,
      state BLOB NOT NULL, lastCommit BLOB NOT NULL
    );
  `);
}

// The guard stays at a stable path across database replacement. Closing the
// connection (including process death) releases its SQLite locks.
function withGuard(file, mode, action) {
  const guard = new DatabaseSync(file + '.guard');
  try {
    // The guard stores no rows. Avoid a leftover rollback journal on SIGKILL.
    guard.exec('PRAGMA journal_mode=MEMORY');
    // BEGIN alone defers the shared lock until SQLite reads a page.
    guard.exec(mode === 'shared' ? 'BEGIN; SELECT count(*) FROM sqlite_schema' : 'BEGIN EXCLUSIVE');
    return action();
  } finally {
    guard.close();
  }
}

function deletionState(file) {
  // The owner already holds the exclusive guard. Never create a missing file.
  statSync(file);
  const db = connect(file);
  try {
    const { deleted, generation, fenceUntil } = snapshot(db);
    if (!deleted) throw Error('conflict: not deleted');
    return { generation, fenceUntil };
  } finally {
    db.close();
  }
}

function ownerRecord({ generation, fenceUntil }) {
  const fields = [generation, fenceUntil];
  const checksum = createHash('sha256').update(encode(fields)).digest('hex');
  return encode([...fields, checksum]);
}

export function retainDeletion(file, remove = () => {}) {
  withGuard(file, 'exclusive', () => {
    writeFileSync(file + '.owner', ownerRecord(deletionState(file)), { flag: 'wx', flush: true });
    remove();
  });
}

export function recoverDeletion(file, expected, checkpoint = () => {}) {
  withGuard(file, 'exclusive', () => recoverLocked(file, expected, checkpoint));
}

function recoverLocked(file, expected, checkpoint) {
  const bytes = readFileSync(file + '.owner');
  let marker;
  try {
    const [generation, fenceUntil] = decode(bytes);
    marker = { generation, fenceUntil };
  } catch {
    throw Error('invalid deletion marker');
  }
  if (!bytes.equals(ownerRecord(marker))) throw Error('invalid deletion marker');
  if (marker.generation !== expected) throw Error('stale recovery');
  checkpoint('validated');
  try {
    restore(file, marker);
  } catch (error) {
    // A previous owner may have died after publication but before consumption.
    if (error.code !== 'EEXIST') throw error;
    if (!bytes.equals(ownerRecord(deletionState(file)))) throw Error('conflict');
  }
  checkpoint('published');
  unlinkSync(file + '.owner');
}

// Only the synthetic owner supplies this committed deletion marker.
export function restore(file, marker, checkpoint = () => {}) {
  if (!Number.isSafeInteger(marker?.generation) || marker.generation < 2 ||
      !Number.isSafeInteger(marker.fenceUntil) || marker.fenceUntil < replayWindow) {
    throw Error('invalid deletion marker');
  }
  const dir = mkdtempSync(join(dirname(file), 'restore-'));
  try {
    const staged = join(dir, 'empty.db');
    const db = connect(staged);
    try {
      schema(db);
      db.prepare('INSERT INTO lifecycle VALUES (?,1,?)').run(marker.generation, marker.fenceUntil);
    } finally {
      db.close();
    }
    checkpoint('before');
    linkSync(staged, file); // Publish only if absent, never replace a successor.
    checkpoint('after');
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

// Start each synthetic launch with accepted sequences 1 and 2.
export function provision(db, actor, assignment) {
  const owner = db.prepare('SELECT generation, deleted FROM lifecycle').get();
  if (owner.deleted || owner.generation !== actor.generation) throw Error('stale binding');
  const stream = encode(actor.stream);
  db.prepare('INSERT INTO source VALUES (?,?,?,NULL,2,0,0)').run(stream, assignment, encode(actor));
  db.prepare('INSERT INTO evidence VALUES (?,1),(?,2)').run(stream, stream);
}

export function snapshot(db, now = 0, stream = 'adapter') {
  const { generation, deleted, fenceUntil } = db.prepare('SELECT * FROM lifecycle').get();
  const id = encode(stream);
  const raw = Boolean(db.prepare('SELECT 1 FROM evidence WHERE stream=? LIMIT 1').get(id));
  const source = db.prepare('SELECT * FROM source WHERE stream=?').get(id);
  const actor = source ? decode(source.identity) : null;
  const { slots } = db.prepare('SELECT count(*) AS slots FROM usage_finalizations').get();
  const rows = db.prepare('SELECT * FROM usage_finalizations WHERE stream=? OR k=?')
    .all(id, actor ? encode(actor.key) : null);
  const row = rows[0];
  if (actor && (actor.generation !== generation || actor.stream !== stream)) throw Error('broken binding');
  if (rows.length > 1 || (row && (!actor || !encode(actor.key).equals(row.k) || !id.equals(row.stream)))) {
    throw Error('broken binding');
  }
  const state = row ? decode(row.state) : null;
  return {
    generation, deleted: Boolean(deleted), fenceUntil, fenced: now < fenceUntil,
    closedAt: source?.closedAt,
    raw, coverage: raw && now < source.closedAt + rawLifetime && state?.[0] === 2 ? state[4] : 'unknown',
    actor, revoked: !source || Boolean(source.revoked), closed: source?.closedAt != null,
    high: source?.high, gap: Boolean(source?.gap), slots, assignment: source?.assignment, state,
    revision: row ? Number(decode(row.lastCommit).commitSequence) : 0,
  };
}

export function transition(db, step, checkpoint = () => {}) {
  db.exec('BEGIN IMMEDIATE');
  let result;
  try {
    const source = snapshot(db, step.now, step.actor?.stream ?? step.stream);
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
  if (step.op === 'recreate') {
    // The driver supplies a later approved binding and preserves the generation
    // advanced by deletion. A duplicate must never reset an active successor.
    if (step.generation !== source.generation || step.actor.generation !== source.generation) {
      throw Error('stale binding');
    }
    if (!source.deleted) {
      if (source.assignment !== step.assignment || !encode(source.actor).equals(encode(step.actor))) {
        throw Error('conflict');
      }
      return;
    }
    if (source.fenced) throw Error('fenced');
    db.exec('UPDATE lifecycle SET deleted=0');
    provision(db, step.actor, step.assignment);
    return;
  }
  if (!source.actor) throw Error('stale binding');
  if (['close', 'restart', 'expire', 'evict'].includes(step.op) &&
      step.generation !== source.generation) throw Error('stale binding');
  const streamId = encode(source.actor.stream);
  if (step.op === 'expire' || step.op === 'evict') {
    if (!source.closed) throw Error('not terminal');
    if (step.op === 'evict' || now >= source.closedAt + rawLifetime) {
      db.prepare('DELETE FROM evidence WHERE stream=?').run(streamId);
    }
    if (now >= source.closedAt + replayWindow) {
      db.prepare(`DELETE FROM usage_finalizations WHERE stream=?
        AND NOT EXISTS (SELECT 1 FROM evidence WHERE stream=?)`).run(streamId, streamId);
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
    db.prepare('UPDATE source SET revoked=1 WHERE stream=?').run(streamId);
    return;
  }
  if (step.op === 'close') {
    if (closed) return source.revoked ? null : state?.[2] ?? null;
    db.prepare('UPDATE source SET closedAt=? WHERE stream=?').run(now, streamId);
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
    db.prepare('INSERT INTO evidence VALUES (?,?)').run(streamId, step.sequence);
    db.prepare('UPDATE source SET high=?, gap=? WHERE stream=?')
      .run(step.sequence, Number(source.gap || step.sequence !== high + 1), streamId);
    return;
  }
  if (step.op === 'declare') {
    if (closed) throw Error('closed');
    if (!Number.isInteger(step.boundary) || step.boundary < 1 || step.boundary > 2147483647) {
      throw Error('invalid boundary');
    }
    if (state && step.boundary !== state[1]) throw Error('conflict');
    if (!state) {
      // BEGIN IMMEDIATE protects both counts until the reservation commits.
      const { used } = db.prepare(`SELECT count(*) AS used FROM usage_finalizations
        JOIN source USING(stream) WHERE assignment=?`).get(source.assignment);
      if (source.slots >= 1000 || used >= 64) throw Error('evidence_capacity');
      save([0, step.boundary, null, null, null]);
    }
    return;
  }
  // Eviction permits exact replay only. It cannot justify a new observation.
  if (step.op === 'record' && (now >= source.closedAt + replayWindow || (!source.raw && state?.[0] !== 2))) {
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
