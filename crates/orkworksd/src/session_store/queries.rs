use super::*;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct HistoryQuery {
    pub(crate) state: Option<String>,
    pub(crate) harness: Option<String>,
    pub(crate) repository: Option<String>,
    pub(crate) branch: Option<String>,
    pub(crate) text: String,
    pub(crate) limit: Option<usize>,
    pub(crate) cursor: Option<Cursor>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub(crate) enum RetentionStage {
    /// Closed sessions that may be archived.
    Archive,
    /// Archived sessions that may be deleted.
    Delete,
}
#[derive(Clone, Debug, Serialize)]
pub(crate) struct RetentionQuery {
    pub(crate) stage: RetentionStage,
    /// Only sessions whose age counts from before this time, in microseconds.
    pub(crate) before: i64,
    /// The last row of the page before this one.
    pub(crate) after: Option<RetentionRow>,
    pub(crate) limit: usize,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct RetentionRow {
    pub(crate) id: String,
    /// Orders the pages of one stage. It has no meaning elsewhere.
    position: i64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Cursor {
    epoch: String,
    #[serde(default)]
    instance: String,
    workspace: String,
    generation: i64,
    digest: String,
    recency: i64,
    id: String,
}
impl Cursor {
    pub(crate) fn from_token(token: &str) -> Result<Self> {
        if token.len() > HISTORY_CURSOR_MAX_BYTES {
            return Err(StoreError::Invalid("invalid history cursor".into()));
        }
        let bytes = URL_SAFE_NO_PAD
            .decode(token)
            .map_err(|_| StoreError::Invalid("invalid history cursor".into()))?;
        Ok(serde_json::from_slice(&bytes)?)
    }

    fn token(&self) -> Result<String> {
        let token = URL_SAFE_NO_PAD.encode(serde_json::to_vec(self)?);
        if token.len() > HISTORY_CURSOR_MAX_BYTES {
            return Err(StoreError::TooLarge);
        }
        Ok(token)
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Summary {
    pub(crate) id: String,
    pub(crate) created_at: String,
    pub(crate) revision: String,
    pub(crate) organization_revision: String,
    pub(crate) state: String,
    pub(crate) recency: i64,
    pub(crate) title: String,
    pub(crate) summary: Option<String>,
    pub(crate) repository: Option<String>,
    pub(crate) branch: Option<String>,
    pub(crate) harness: String,
    pub(crate) model: String,
    pub(crate) native_id: Option<String>,
    pub(crate) preview_truncated: bool,
}
#[derive(Debug)]
pub(super) struct LiveRows {
    pub(super) rows: Vec<Summary>,
    pub(super) history_generation: i64,
}

#[derive(Debug, Serialize)]
pub(crate) struct Page {
    pub(crate) rows: Vec<Summary>,
    pub(crate) cursor: Option<Cursor>,
    pub(crate) has_more: bool,
    pub(crate) generation: i64,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct HistoryPage<'a> {
    rows: &'a [Summary],
    cursor: Option<String>,
    has_more: bool,
    generation: String,
}

impl Page {
    pub(crate) fn encode(&self) -> Result<Vec<u8>> {
        self.encode_rows(&self.rows)
    }

    fn envelope_size(&self) -> Result<usize> {
        Ok(self.encode_rows(&[])?.len())
    }

    fn encode_rows(&self, rows: &[Summary]) -> Result<Vec<u8>> {
        let cursor = self.cursor.as_ref().map(Cursor::token).transpose()?;
        Ok(serde_json::to_vec(&HistoryPage {
            rows,
            cursor,
            has_more: self.has_more,
            generation: self.generation.to_string(),
        })?)
    }
}

// 960 preview characters * worst-case 6 JSON bytes, plus bounded exact
// identity/revision fields and envelope, stays below 8 KiB even for controls.
const SUMMARY_SELECT:&str = "SELECT s.id,s.created_at,s.revision,coalesce(o.revision,'0'),s.state,s.recency,
substr(s.title,1,192),substr(s.summary,1,320),substr(s.repository,1,128),substr(s.branch,1,64),substr(s.harness,1,64),substr(s.model,1,64),substr(s.native_id,1,128),(length(CAST(coalesce(s.title,'') AS BLOB))>length(CAST(coalesce(substr(s.title,1,192),'') AS BLOB)) OR length(CAST(coalesce(s.summary,'') AS BLOB))>length(CAST(coalesce(substr(s.summary,1,320),'') AS BLOB)) OR length(CAST(coalesce(s.repository,'') AS BLOB))>length(CAST(coalesce(substr(s.repository,1,128),'') AS BLOB)) OR length(CAST(coalesce(s.branch,'') AS BLOB))>length(CAST(coalesce(substr(s.branch,1,64),'') AS BLOB)) OR length(CAST(coalesce(s.harness,'') AS BLOB))>length(CAST(coalesce(substr(s.harness,1,64),'') AS BLOB)) OR length(CAST(coalesce(s.model,'') AS BLOB))>length(CAST(coalesce(substr(s.model,1,64),'') AS BLOB)) OR length(CAST(coalesce(s.native_id,'') AS BLOB))>length(CAST(coalesce(substr(s.native_id,1,128),'') AS BLOB)))
 FROM sessions s LEFT JOIN organization o ON o.id=s.id AND o.created_at=s.created_at";
fn summary(row: &rusqlite::Row<'_>) -> rusqlite::Result<Summary> {
    Ok(Summary {
        id: row.get(0)?,
        created_at: row.get(1)?,
        revision: row.get(2)?,
        organization_revision: row.get(3)?,
        state: row.get(4)?,
        recency: row.get(5)?,
        title: row.get(6)?,
        summary: row.get(7)?,
        repository: row.get(8)?,
        branch: row.get(9)?,
        harness: row.get(10)?,
        model: row.get(11)?,
        native_id: row.get(12)?,
        preview_truncated: row.get(13)?,
    })
}
pub(super) fn tokens(conn: &Connection, text: &str) -> Result<Option<String>> {
    if text.len() > 256
        || text.chars().any(|c| {
            matches!(c, '"' | '*' | ':' | '(' | ')' | '^' | '{' | '}' | '+')
                || (c.is_control() && !c.is_whitespace())
        })
        || text
            .split_whitespace()
            .any(|word| matches!(word, "OR" | "AND" | "NOT" | "NEAR") || word.starts_with('-'))
    {
        return Err(StoreError::Invalid("invalid metadata search".into()));
    }
    if text.trim().is_empty() {
        return Ok(None);
    }
    conn.execute("DELETE FROM temp.query_tokens", [])?;
    conn.execute(
        "INSERT INTO temp.query_tokens(rowid,text) VALUES(1,?1)",
        [text],
    )?;
    let mut stmt =
        conn.prepare("SELECT term FROM temp.query_vocabulary ORDER BY offset LIMIT 9")?;
    let terms = stmt
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if terms.is_empty() || terms.len() > 8 {
        return Err(StoreError::Invalid("invalid metadata search".into()));
    }
    let last = terms.len() - 1;
    Ok(Some(
        terms
            .into_iter()
            .enumerate()
            .map(|(i, term)| {
                format!(
                    "\"{}\"{}",
                    term.replace('"', "\"\""),
                    if i == last { "*" } else { "" }
                )
            })
            .collect::<Vec<_>>()
            .join(" AND "),
    ))
}
type Expired = Box<dyn FnMut() -> bool + Send>;
/// Computing time that one read may take. Waiting for the disk does not count, or
/// the first page of a cold database would fail on a slow disk.
const READ_COMPUTATION: Duration = Duration::from_millis(100);
/// Time after which a read stops whatever it waited for. A queued save expires after
/// two seconds, so this leaves it half of that behind a read from a slow disk.
const READ_ELAPSED: Duration = Duration::from_secs(1);
/// Interrupts reads on `conn` once its time is up, until it is dropped.
///
/// `Connection::progress_handler` needs `&mut Connection`, which would bar the
/// reads this guards. So it registers the handler itself and owns it.
pub(super) struct ReadBudget<'a> {
    conn: &'a Connection,
    expired: *mut Expired,
}
unsafe extern "C" fn read_expired(expired: *mut std::ffi::c_void) -> std::ffi::c_int {
    // SAFETY: `ReadBudget` keeps this allocation until it has removed the handler,
    // and SQLite calls it only on the thread that is using the connection.
    let expired = unsafe { &mut *expired.cast::<Expired>() };
    // A panic must not cross into C. It ends the read.
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(expired))
        .unwrap_or(true)
        .into()
}
impl<'a> ReadBudget<'a> {
    pub(super) fn new(conn: &'a Connection) -> Self {
        Self::with_limits(conn, READ_COMPUTATION, READ_ELAPSED)
    }
    fn with_limits(conn: &'a Connection, computation: Duration, elapsed: Duration) -> Self {
        let started = std::time::Instant::now();
        let computed = thread_computation();
        Self::until(conn, move || {
            started.elapsed() >= elapsed
                || thread_computation().saturating_sub(computed) >= computation
        })
    }
    #[cfg(test)]
    fn with_clock(
        conn: &'a Connection,
        now: impl FnMut() -> std::time::Instant + Send + 'static,
    ) -> Self {
        Self::with_deadline_and_clock(conn, READ_COMPUTATION, now)
    }
    pub(super) fn with_deadline_and_clock(
        conn: &'a Connection,
        limit: Duration,
        mut now: impl FnMut() -> std::time::Instant + Send + 'static,
    ) -> Self {
        let deadline = now() + limit;
        Self::until(conn, move || now() >= deadline)
    }
    fn until(conn: &'a Connection, expired: impl FnMut() -> bool + Send + 'static) -> Self {
        let expired: Expired = Box::new(expired);
        let expired = Box::into_raw(Box::new(expired));
        // SAFETY: the handle is open for as long as `conn` is borrowed, and
        // `expired` lives until `drop`. `Connection` is not `Sync`, so no other
        // thread is using it.
        unsafe {
            rusqlite::ffi::sqlite3_progress_handler(
                conn.handle(),
                1000,
                Some(read_expired),
                expired.cast(),
            );
        }
        Self { conn, expired }
    }
}
impl Drop for ReadBudget<'_> {
    fn drop(&mut self) {
        // SAFETY: as in `until`. The handler goes before its state.
        unsafe {
            rusqlite::ffi::sqlite3_progress_handler(
                self.conn.handle(),
                0,
                None,
                std::ptr::null_mut(),
            );
            drop(Box::from_raw(self.expired));
        }
    }
}
/// Processor time that the calling thread has used.
#[cfg(unix)]
fn thread_computation() -> Duration {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `time` is a valid place for the result. Linux and macOS have this
    // clock for every thread, so the call cannot fail.
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut time) };
    Duration::new(time.tv_sec as u64, time.tv_nsec as u32)
}
/// Processor time that the calling thread has used.
#[cfg(windows)]
fn thread_computation() -> Duration {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadTimes};
    const ZERO: FILETIME = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let [mut created, mut ended, mut kernel, mut user] = [ZERO; 4];
    // SAFETY: the four places are valid for the results, and the handle of the
    // calling thread needs no closing.
    unsafe {
        GetThreadTimes(
            GetCurrentThread(),
            &mut created,
            &mut ended,
            &mut kernel,
            &mut user,
        )
    };
    let ticks =
        |time: FILETIME| (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
    Duration::from_nanos((ticks(kernel) + ticks(user)) * 100)
}
impl Database {
    pub(super) fn history(&self, query: HistoryQuery) -> Result<Page> {
        self.history_within(query, |conn| ReadBudget::new(conn))
    }
    #[cfg(test)]
    fn history_with_clock(
        &self,
        query: HistoryQuery,
        now: impl FnMut() -> std::time::Instant + Send + 'static,
    ) -> Result<Page> {
        self.history_within(query, |conn| ReadBudget::with_clock(conn, now))
    }
    fn history_within(
        &self,
        query: HistoryQuery,
        budget: impl FnOnce(&Connection) -> ReadBudget<'_>,
    ) -> Result<Page> {
        use sha2::{Digest, Sha256};
        let limit = query.limit.unwrap_or(50);
        if !(1..=100).contains(&limit)
            || query
                .state
                .as_deref()
                .is_some_and(|s| !matches!(s, "closed" | "archived" | "all"))
        {
            return Err(StoreError::Invalid("invalid history query".into()));
        }
        for value in [&query.harness, &query.repository, &query.branch]
            .into_iter()
            .flatten()
        {
            if value.len() > 4096 {
                return Err(StoreError::TooLarge);
            }
        }
        let _budget = budget(&self.conn);
        let search = tokens(&self.conn, &query.text)?;
        let digest = hex::encode(Sha256::digest(serde_json::to_vec(&(
            &query.state,
            &query.harness,
            &query.repository,
            &query.branch,
            &query.text,
        ))?));
        let tx = self.conn.unchecked_transaction()?;
        let (epoch, workspace, generation): (String, String, i64) = tx.query_row(
            "SELECT epoch,workspace,generation FROM store_header",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let workspace = hex::encode(Sha256::digest(workspace.as_bytes()));
        if let Some(c) = &query.cursor {
            if serde_json::to_vec(c)?.len() > HISTORY_CURSOR_MAX_BYTES
                || c.epoch != epoch
                || c.instance != self.history_cursor_instance
                || c.workspace != workspace
                || c.generation != generation
                || c.digest != digest
            {
                return Err(StoreError::Conflict);
            }
        }
        let mut sql = format!("{SUMMARY_SELECT} WHERE s.deleted=0");
        let mut values: Vec<rusqlite::types::Value> = Vec::new();
        match query.state.as_deref().unwrap_or("all") {
            "closed" | "archived" => {
                sql.push_str(" AND s.state=?");
                values.push(query.state.clone().unwrap_or_default().into());
            }
            // Without the plus, SQLite may read by state and then sort every match.
            _ => sql.push_str(" AND +s.state IN ('closed','unknown')"),
        }
        for (column, value) in [
            ("harness", &query.harness),
            ("repository", &query.repository),
            ("branch", &query.branch),
        ] {
            if let Some(value) = value {
                sql.push_str(&format!(" AND s.{column}=?"));
                values.push(value.clone().into());
            }
        }
        if let Some(search) = search {
            // The history indexes hold `search_rowid` and the text index holds `rowid`,
            // so only the rows of the page are opened.
            sql.push_str(
                " AND s.search_rowid IN (SELECT rowid FROM metadata_search WHERE metadata_search MATCH ?)",
            );
            values.push(search.into());
        }
        if let Some(c) = query.cursor {
            sql.push_str(" AND (s.recency,s.id)<(?,?)");
            values.push(c.recency.into());
            values.push(c.id.into());
        }
        sql.push_str(" ORDER BY s.recency DESC,s.id DESC LIMIT ?");
        values.push(((limit + 1) as i64).into());
        let mut statement = tx.prepare(&sql)?;
        let mut records = statement.query(rusqlite::params_from_iter(values))?;
        let mut page = Page {
            rows: Vec::new(),
            cursor: None,
            has_more: false,
            generation,
        };
        let mut row_bytes = 0;
        let mut row_sizes = Vec::new();
        let empty_page_size = page.envelope_size()?;
        while let Some(row) = records.next()? {
            if page.rows.len() == limit {
                page.has_more = true;
                break;
            }
            let row = summary(row)?;
            let size = serde_json::to_vec(&row)?.len();
            if size > SESSION_SUMMARY_MAX_BYTES {
                return Err(StoreError::TooLarge);
            }
            let size_with_separator = size + usize::from(!page.rows.is_empty());
            if empty_page_size + row_bytes + size_with_separator > HISTORY_PAGE_MAX_BYTES {
                page.has_more = true;
                break;
            }
            row_bytes += size_with_separator;
            row_sizes.push(size_with_separator);
            page.rows.push(row);
        }
        drop(records);
        drop(statement);
        tx.commit()?;

        // A complete page needs no continuation. Otherwise choose the longest
        // prefix that fits with its own encoded cursor, including JSON overhead.
        if page.has_more {
            loop {
                let last = page.rows.last().ok_or(StoreError::TooLarge)?;
                page.cursor = Some(Cursor {
                    epoch: epoch.clone(),
                    instance: self.history_cursor_instance.clone(),
                    workspace: workspace.clone(),
                    generation,
                    digest: digest.clone(),
                    recency: last.recency,
                    id: last.id.clone(),
                });
                if row_bytes + page.envelope_size()? <= HISTORY_PAGE_MAX_BYTES {
                    break;
                }
                row_bytes -= row_sizes.pop().ok_or(StoreError::TooLarge)?;
                page.rows.truncate(row_sizes.len());
            }
        }
        Ok(page)
    }
    pub(super) fn live(&self, ids: &[String]) -> Result<LiveRows> {
        if live_response_byte_bound(ids.len()) > LIVE_RESPONSE_MAX_BYTES {
            return Err(StoreError::TooLarge);
        }
        let _budget = ReadBudget::new(&self.conn);
        let tx = self.conn.unchecked_transaction()?;
        let history_generation =
            tx.query_row("SELECT generation FROM store_header", [], |row| row.get(0))?;
        let mut statement =
            tx.prepare(&format!("{SUMMARY_SELECT} WHERE s.deleted=0 AND s.id=?1"))?;
        let mut result = Vec::with_capacity(ids.len());
        for id in ids {
            let row = statement
                .query_row([id], summary)
                .optional()?
                .ok_or(StoreError::Missing)?;
            if serde_json::to_vec(&row)?.len() > SESSION_SUMMARY_MAX_BYTES {
                return Err(StoreError::TooLarge);
            }
            result.push(row);
        }
        drop(statement);
        tx.commit()?;
        Ok(LiveRows {
            rows: result,
            history_generation,
        })
    }
    pub(super) fn exists(&self, ids: &[String]) -> Result<Vec<String>> {
        if ids.len() > 256 {
            return Err(StoreError::TooLarge);
        }
        let _budget = ReadBudget::new(&self.conn);
        let tx = self.conn.unchecked_transaction()?;
        let mut statement = tx.prepare("SELECT id FROM sessions WHERE id=?1 AND deleted=0")?;
        let mut found = Vec::new();
        for id in ids {
            if let Some(id) = statement.query_row([id], |r| r.get(0)).optional()? {
                found.push(id);
            }
        }
        drop(statement);
        tx.commit()?;
        Ok(found)
    }
    /// A cheap first choice for one retention stage. The exact rule is applied to each
    /// session's own record before anything is done to it.
    pub(super) fn retention(&self, query: &RetentionQuery) -> Result<Vec<RetentionRow>> {
        if !(1..=100).contains(&query.limit) {
            return Err(StoreError::TooLarge);
        }
        let _budget = ReadBudget::new(&self.conn);
        // Favorites never expire. An unreadable restore time, archive time or cleanup
        // status compares as NULL, which protects that row alone. The two favorite
        // flags must agree that the session is not one; comparing them last keeps that
        // read off protected rows, because `sessions.favorited` sits behind up to 1 MiB
        // of metadata.
        let mut statement = self.conn.prepare(match query.stage {
            // A restore restarts the clock. `unixepoch` drops fractions, so round the
            // restore time up. Archiving settles a worktree, so that is no obstacle.
            RetentionStage::Archive => {
                "SELECT s.id,s.retention_at FROM sessions s LEFT JOIN organization o ON o.id=s.id
                 WHERE s.deleted=0 AND s.state='closed'
                   AND s.retention_at IS NOT NULL AND s.retention_at<?1
                   AND (s.retention_at,s.id)>(?2,?3)
                   AND (o.id IS NULL OR (o.favorited=0
                     AND (o.restored_at IS NULL OR (unixepoch(o.restored_at)+1)*1000000<=?1)))
                   AND s.favorited=COALESCE(o.favorited,0)
                   AND NOT EXISTS (SELECT 1 FROM transfer_fences tf WHERE tf.session_id=s.id)
                 ORDER BY s.retention_at,s.id LIMIT ?4"
            }
            // A session that may still have its worktree is never deleted automatically.
            // CROSS JOIN reads the small organization rows first, in the order of the page.
            RetentionStage::Delete => {
                "SELECT o.id,0 FROM organization o CROSS JOIN sessions s ON s.id=o.id
                 WHERE (0,o.id)>(?2,?3) AND o.favorited=0
                   AND unixepoch(o.archived_at)*1000000<?1
                   AND (o.managed_worktree IS NULL
                     OR json_extract(o.managed_worktree,'$.cleanupStatus')='removed')
                   AND s.deleted=0 AND s.state='archived' AND s.favorited=0
                   AND NOT EXISTS (SELECT 1 FROM transfer_fences tf WHERE tf.session_id=s.id)
                 ORDER BY o.id LIMIT ?4"
            }
        })?;
        let (position, id) = match &query.after {
            Some(row) => (row.position, row.id.as_str()),
            None => (i64::MIN, ""),
        };
        let page = rusqlite::params![query.before, position, id, query.limit as i64];
        let rows = statement
            .query_map(page, |r| {
                Ok(RetentionRow {
                    id: r.get(0)?,
                    position: r.get(1)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }
}
#[cfg(test)]
mod tests {
    use super::super::tests::{closed_document, document};
    use super::*;
    /// The IDs of every page of one stage.
    fn expired(db: &Database, stage: RetentionStage, before: i64, limit: usize) -> Vec<String> {
        let (mut found, mut after) = (Vec::new(), None);
        loop {
            let query = RetentionQuery {
                stage,
                before,
                after,
                limit,
            };
            let page = db.retention(&query).unwrap();
            assert!(page.len() <= limit);
            after = page.last().cloned();
            if after.is_none() {
                return found;
            }
            found.extend(page.into_iter().map(|row| row.id));
        }
    }
    #[test]
    fn bundled_sqlite_has_the_wal_page_size_fix() {
        // RUSTSEC-2026-0459, fixed in 3.54.0 (ADR 0158).
        assert!(rusqlite::version_number() >= 3_054_000);
    }
    #[test]
    fn read_budget_interrupts_computation_instead_of_returning_an_empty_result() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::create(&dir.path().join("v1.sqlite"), "/workspace").unwrap();
        let budget = ReadBudget::new(&db.conn);
        let result=db.conn.query_row("WITH RECURSIVE work(n) AS (VALUES(0) UNION ALL SELECT n+1 FROM work WHERE n<1000000000) SELECT sum(n) FROM work",[],|r|r.get::<_,i64>(0));
        assert!(matches!(
            result.map_err(StoreError::from),
            Err(StoreError::Expired)
        ));
        drop(budget);
        assert!(
            db.get("missing").unwrap().is_none(),
            "deadline hook is cleared after capture"
        );
    }
    /// Waits as a read of a cold page does, then computes enough for SQLite to ask
    /// whether the time is up.
    fn read_from_a_slow_disk(conn: &Connection, wait: Duration) -> Result<i64> {
        std::thread::sleep(wait);
        Ok(conn.query_row(
            "WITH RECURSIVE work(n) AS (VALUES(0) UNION ALL SELECT n+1 FROM work WHERE n<2000)
             SELECT max(n) FROM work",
            [],
            |row| row.get(0),
        )?)
    }
    #[test]
    fn a_slow_disk_does_not_use_up_the_computing_time_of_a_read() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::create(&dir.path().join("v1.sqlite"), "/workspace").unwrap();
        let _budget = ReadBudget::new(&db.conn);
        let read = read_from_a_slow_disk(&db.conn, READ_COMPUTATION * 2);
        assert_eq!(read.unwrap(), 2000);
    }
    #[test]
    fn a_read_stops_when_the_disk_takes_far_too_long() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::create(&dir.path().join("v1.sqlite"), "/workspace").unwrap();
        let elapsed = Duration::from_millis(50);
        let _budget = ReadBudget::with_limits(&db.conn, Duration::MAX, elapsed);
        let read = read_from_a_slow_disk(&db.conn, elapsed);
        assert!(matches!(read, Err(StoreError::Expired)));
    }
    #[test]
    fn cursor_binds_long_workspace_identity_without_exceeding_its_byte_cap() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Database::create(
            &dir.path().join("v1.sqlite"),
            &format!("/{}", "workspace".repeat(400)),
        )
        .unwrap();
        db.insert(closed_document("a")).unwrap();
        db.insert(closed_document("b")).unwrap();
        let first = db
            .history(HistoryQuery {
                limit: Some(1),
                ..Default::default()
            })
            .unwrap();
        let second = db
            .history(HistoryQuery {
                limit: Some(1),
                cursor: first.cursor,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(second.rows[0].id, "a");
    }
    #[test]
    fn all_unarchived_filter_excludes_archived_history() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Database::create(&dir.path().join("v1.sqlite"), "/workspace").unwrap();
        db.insert(closed_document("closed")).unwrap();
        db.insert(closed_document("archived")).unwrap();
        db.organize("archived", "2026-01-01T00:00:00Z", "0", "archived")
            .unwrap();
        for state in [None, Some("all".into())] {
            let page = db
                .history(HistoryQuery {
                    state,
                    ..Default::default()
                })
                .unwrap();
            assert_eq!(
                page.rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
                ["closed"]
            );
        }
        let page = db
            .history(HistoryQuery {
                state: Some("archived".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(page.rows[0].id, "archived");
    }
    #[test]
    fn json_escaped_display_values_still_fit_and_make_paging_progress() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Database::create(&dir.path().join("v1.sqlite"), "/workspace").unwrap();
        let mut value = closed_document("escaped");
        for field in [
            "label",
            "summary",
            "repoRoot",
            "branch",
            "harnessId",
            "modelId",
        ] {
            value[field] = serde_json::json!("\u{1}".repeat(2000));
        }
        value["createdAt"] = serde_json::json!("\u{1}".repeat(256));
        db.insert(value).unwrap();
        let page = db.history(HistoryQuery::default()).unwrap();
        assert_eq!(page.rows.len(), 1);
        assert!(serde_json::to_vec(&page.rows[0]).unwrap().len() <= 8192);
        assert!(page.rows[0].preview_truncated);
        assert_eq!(
            db.get("escaped").unwrap().unwrap()["summary"]
                .as_str()
                .unwrap()
                .len(),
            2000
        );
        assert_eq!(db.live(&["escaped".into()]).unwrap().rows.len(), 1);
    }
    #[test]
    fn recorded_git_facts_survive_checkout_changes_removal_and_store_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let checkout = dir.path().join("checkout");
        let repo = git2::Repository::init(&checkout).unwrap();
        repo.set_head("refs/heads/recorded-history").unwrap();
        let tree = repo
            .find_tree(repo.index().unwrap().write_tree().unwrap())
            .unwrap();
        let signature = git2::Signature::now("Test", "test@example.com").unwrap();
        let commit = repo
            .commit(Some("HEAD"), &signature, &signature, "initial", &tree, &[])
            .unwrap();
        repo.branch("current-history", &repo.find_commit(commit).unwrap(), false)
            .unwrap();
        let root = checkout.to_str().unwrap();
        let repository_preview: String = root.chars().take(128).collect();
        let binding = serde_json::json!({"root": root, "commonDir": repo.path()});
        let path = dir.path().join("v1.sqlite");
        let mut db = Database::create(&path, "/workspace").unwrap();

        let mut recorded = closed_document("recorded");
        recorded["cwd"] = serde_json::json!(root);
        recorded["repoRoot"] = serde_json::json!(root);
        recorded["branch"] = serde_json::json!("recorded-history");
        recorded["worktreeBinding"] = binding.clone();
        db.insert(recorded).unwrap();
        let mut unknown = closed_document("unknown");
        unknown["cwd"] = serde_json::json!(root);
        unknown["repoRoot"] = serde_json::Value::Null;
        unknown["branch"] = serde_json::Value::Null;
        db.insert(unknown).unwrap();

        let original = db.get("recorded").unwrap().unwrap();
        let original_unknown = db.get("unknown").unwrap().unwrap();
        assert_eq!(original["repoRoot"], root);
        assert_eq!(original["branch"], "recorded-history");
        assert_eq!(original["worktreeBinding"], binding);
        assert_eq!(original["createdAt"], "2026-01-01T00:00:00Z");
        assert_eq!(original_unknown["branch"], serde_json::Value::Null);
        assert_eq!(original_unknown["repoRoot"], serde_json::Value::Null);
        let initial_page = db.history(HistoryQuery::default()).unwrap();
        assert_eq!(initial_page.rows.len(), 2);
        let unknown_row = initial_page
            .rows
            .iter()
            .find(|row| row.id == "unknown")
            .unwrap();
        assert!(unknown_row.repository.is_none());
        assert!(unknown_row.branch.is_none());
        let original_rows = serde_json::to_value(&initial_page.rows).unwrap();

        let assert_recorded_history = |db: &Database| {
            assert_eq!(db.get("recorded").unwrap().unwrap(), original);
            assert_eq!(db.get("unknown").unwrap().unwrap(), original_unknown);
            let page = db.history(HistoryQuery::default()).unwrap();
            assert_eq!(page.generation, initial_page.generation);
            assert_eq!(serde_json::to_value(&page.rows).unwrap(), original_rows);
            for query in [
                HistoryQuery {
                    repository: Some(root.into()),
                    ..Default::default()
                },
                HistoryQuery {
                    branch: Some("recorded-history".into()),
                    ..Default::default()
                },
                HistoryQuery {
                    text: "recorded-history".into(),
                    ..Default::default()
                },
            ] {
                let recorded_page = db.history(query).unwrap();
                assert_eq!(recorded_page.rows.len(), 1);
                assert_eq!(recorded_page.rows[0].id, "recorded");
                assert_eq!(
                    recorded_page.rows[0].repository.as_deref(),
                    Some(repository_preview.as_str())
                );
                assert_eq!(
                    recorded_page.rows[0].branch.as_deref(),
                    Some("recorded-history")
                );
            }
            for query in [
                HistoryQuery {
                    branch: Some("current-history".into()),
                    ..Default::default()
                },
                HistoryQuery {
                    text: "current-history".into(),
                    ..Default::default()
                },
            ] {
                assert!(db.history(query).unwrap().rows.is_empty());
            }
        };

        assert_eq!(repo.head().unwrap().shorthand(), Some("recorded-history"));
        assert_recorded_history(&db);
        repo.set_head("refs/heads/current-history").unwrap();
        assert_eq!(repo.head().unwrap().shorthand(), Some("current-history"));
        assert_recorded_history(&db);
        drop(tree);
        drop(repo);
        std::fs::remove_dir_all(&checkout).unwrap();
        assert!(!checkout.exists());
        assert_recorded_history(&db);
        drop(db);
        let db = Database::open(&path, "/workspace").unwrap();
        assert_recorded_history(&db);
    }
    #[test]
    fn literal_search_uses_unicode61_for_native_ids_paths_and_token_limits() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Database::create(&dir.path().join("v1.sqlite"), "/workspace").unwrap();
        let mut value = closed_document("punctuation");
        value["repoRoot"] = serde_json::json!("/work/orkworks.git");
        value["branch"] = serde_json::json!("feature/sqlite");
        value["label"] = serde_json::json!("Cafe\u{301} durable");
        value["resume"] = serde_json::json!({"state":"available","preferredStrategy":"exact","harnessSessionId":"019f9abc-2234-474d-9cea-394e5e47aad9","latestFallback":false});
        db.insert(value).unwrap();
        for text in [
            "feature/sqlite",
            "orkworks.git",
            "019f9abc-2234-474d-9cea-394e5e47aad9",
            "Cafe\u{301}",
        ] {
            let page = db
                .history(HistoryQuery {
                    text: text.into(),
                    ..Default::default()
                })
                .unwrap();
            assert_eq!(page.rows.len(), 1, "{text}");
        }
        assert!(db
            .history(HistoryQuery {
                text: "a-b-c-d-e-f-g-h-i".into(),
                ..Default::default()
            })
            .is_err());
    }
    #[test]
    fn retention_uses_only_valid_last_activity_without_history_fallbacks() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Database::create(&dir.path().join("v1.sqlite"), "/workspace").unwrap();
        let mut invalid = closed_document("invalid-activity");
        invalid["createdAt"] = serde_json::json!("2000-01-01T00:00:00Z");
        invalid["lastActivity"] = serde_json::json!("invalid");
        invalid["lastOutputAt"] = serde_json::Value::Null;
        db.insert(invalid).unwrap();
        let mut old = closed_document("old-activity");
        old["lastActivity"] = serde_json::json!("2020-01-01T00:00:00Z");
        old["lastOutputAt"] = serde_json::json!("2030-01-01T00:00:00Z");
        db.insert(old).unwrap();
        assert_eq!(
            expired(&db, RetentionStage::Archive, 1_735_689_600_000_000, 100),
            ["old-activity"]
        );
    }
    #[test]
    fn bounded_history_uses_indexed_summaries_ties_and_generation_bound_cursors() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Database::create(&dir.path().join("v1.sqlite"), "/workspace").unwrap();
        for id in ["a", "b", "c"] {
            db.insert(closed_document(id)).unwrap();
        }
        db.insert(document("live")).unwrap();
        let first = db
            .history(HistoryQuery {
                limit: Some(2),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(
            first.rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            ["c", "b"]
        );
        assert!(first.has_more);
        let second = db
            .history(HistoryQuery {
                limit: Some(2),
                cursor: first.cursor.clone(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(
            second
                .rows
                .iter()
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>(),
            ["a"]
        );
        assert!(!second.has_more);
        db.insert(closed_document("d")).unwrap();
        assert!(matches!(
            db.history(HistoryQuery {
                limit: Some(2),
                cursor: first.cursor,
                ..Default::default()
            }),
            Err(StoreError::Conflict)
        ));
        assert_eq!(db.live(&["live".into()]).unwrap().rows.len(), 1);
        assert_eq!(db.exists(&["a".into(), "missing".into()]).unwrap(), ["a"]);
        let plan:String=db.conn.query_row("EXPLAIN QUERY PLAN SELECT id FROM sessions WHERE deleted=0 AND state='closed' ORDER BY recency DESC,id DESC LIMIT 100",[],|r|r.get(3)).unwrap();
        assert!(plan.contains("history_state"), "{plan}");
    }
    /// Pages that a read asks for, in memory or on disk.
    fn pages_read(db: &Database, read: impl FnOnce(&Database)) -> i32 {
        let status = || {
            [
                rusqlite::ffi::SQLITE_DBSTATUS_CACHE_HIT,
                rusqlite::ffi::SQLITE_DBSTATUS_CACHE_MISS,
            ]
            .map(|counter| {
                let (mut current, mut highest) = (0, 0);
                // SAFETY: the connection is open and the two counters outlive the call.
                let result = unsafe {
                    rusqlite::ffi::sqlite3_db_status(
                        db.conn.handle(),
                        counter,
                        &mut current,
                        &mut highest,
                        0,
                    )
                };
                assert_eq!(result, rusqlite::ffi::SQLITE_OK);
                current
            })
            .iter()
            .sum::<i32>()
        };
        let before = status();
        read(db);
        status() - before
    }
    /// A search that opens every session's record misses the time limit at 100,000.
    #[test]
    fn a_search_does_not_open_the_record_of_every_session() {
        const SESSIONS: i32 = 3_000;
        let dir = tempfile::tempdir().unwrap();
        let mut db = Database::create(&dir.path().join("v1.sqlite"), "/workspace").unwrap();
        let mut document = closed_document("first");
        document["label"] = "common needle".into();
        document["harnessId"] = "codex".into();
        db.insert(document).unwrap();
        db.conn
            .execute_batch(&format!(
                "WITH RECURSIVE n(i) AS (SELECT 2 UNION ALL SELECT i+1 FROM n WHERE i<{SESSIONS})
                 INSERT INTO sessions SELECT 'copy-'||i, created_at, revision, i, retention_at,
                   json_set(metadata,'$.task',hex(zeroblob(1500))), state, harness, model,
                   repository, branch, native_id, outcome, recency+i, 'common', summary,
                   favorited, deleted FROM n, sessions WHERE id='first';
                 INSERT INTO metadata_search(rowid,id,title,summary)
                   SELECT search_rowid,id,title,hex(zeroblob(1500)) FROM sessions WHERE id!='first';"
            ))
            .unwrap();
        for state in [None, Some("closed")] {
            for harness in [None, Some("codex")] {
                for (text, found) in [("needle", 1), ("common", 50)] {
                    let query = HistoryQuery {
                        state: state.map(Into::into),
                        harness: harness.map(Into::into),
                        text: text.into(),
                        ..Default::default()
                    };
                    let pages = pages_read(&db, |db| {
                        assert_eq!(db.history(query).unwrap().rows.len(), found);
                    });
                    assert!(
                        pages < SESSIONS / 2,
                        "{state:?} {harness:?} {text}: {pages} pages"
                    );
                }
            }
        }
    }
    #[test]
    fn history_cursor_expires_after_reopening_database() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v1.sqlite");
        let query = |cursor| HistoryQuery {
            limit: Some(1),
            cursor,
            ..Default::default()
        };

        let mut db = Database::create(&path, "/workspace").unwrap();
        for id in ["a", "b"] {
            db.insert(closed_document(id)).unwrap();
        }
        let epoch = db.opening_identity().unwrap();
        let first = db.history(query(None)).unwrap();
        assert!(first.has_more);
        let older = db.history(query(first.cursor.clone())).unwrap();
        assert_eq!(older.rows[0].id, "a");
        drop(db);

        let reopened = Database::open(&path, "/workspace").unwrap();
        assert_eq!(reopened.opening_identity().unwrap(), epoch);
        let fresh = reopened.history(query(None)).unwrap();
        assert_eq!(fresh.generation, first.generation);
        assert!(matches!(
            reopened.history(query(first.cursor)),
            Err(StoreError::Conflict)
        ));
        let mut old_format = serde_json::to_value(&fresh.cursor).unwrap();
        old_format.as_object_mut().unwrap().remove("instance");
        let old_format = serde_json::from_value(old_format).unwrap();
        assert!(matches!(
            reopened.history(query(Some(old_format))),
            Err(StoreError::Conflict)
        ));
        let encoded = serde_json::to_string(&fresh.cursor).unwrap();
        let fresh_cursor = serde_json::from_str(&encoded).unwrap();
        let older = reopened.history(query(fresh_cursor)).unwrap();
        assert_eq!(older.rows[0].id, "a");
        assert!(!older.has_more);
    }

    #[test]
    fn metadata_search_is_literal_bounded_and_transactionally_current() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Database::create(&dir.path().join("v1.sqlite"), "/workspace").unwrap();
        let mut value = closed_document("search");
        value["label"] = serde_json::json!("SQLite durable history");
        db.insert(value).unwrap();
        let p = db
            .history(HistoryQuery {
                text: "sqlite dur".into(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(p.rows.len(), 1);
        for text in [
            "sqlite OR other",
            "sqlite*",
            "a b c d e f g h i",
            &"x".repeat(257),
        ] {
            assert!(
                db.history(HistoryQuery {
                    text: text.into(),
                    ..Default::default()
                })
                .is_err(),
                "{text}"
            );
        }
        assert!(db
            .history(HistoryQuery {
                text: "absent".into(),
                ..Default::default()
            })
            .unwrap()
            .rows
            .is_empty());
    }
    #[test]
    fn summary_budget_progresses_without_reading_or_truncating_canonical_records() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Database::create(&dir.path().join("v1.sqlite"), "/workspace").unwrap();
        for i in 0..40 {
            let mut value = closed_document(&format!("id-{i:02}"));
            value["label"] = serde_json::json!("é".repeat(20_000));
            value["summary"] = serde_json::json!("字".repeat(20_000));
            db.insert(value).unwrap();
        }
        use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
        // Enforce the summary-only read independently of elapsed wall time.
        db.conn
            .authorizer(Some(|context: AuthContext<'_>| {
                if matches!(
                    context.action,
                    AuthAction::Read {
                        table_name: "sessions",
                        column_name: "metadata"
                    }
                ) {
                    Authorization::Deny
                } else {
                    Authorization::Allow
                }
            }))
            .unwrap();
        // Payload bounds do not depend on how long the test thread is descheduled.
        let started = std::time::Instant::now();
        let page = db
            .history_with_clock(
                HistoryQuery {
                    limit: Some(100),
                    ..Default::default()
                },
                move || started,
            )
            .unwrap();
        assert_eq!(page.rows.len(), 40);
        assert!(!page.has_more);
        assert!(serde_json::to_vec(&page).unwrap().len() <= 256 * 1024);
        for row in &page.rows {
            assert!(serde_json::to_vec(row).unwrap().len() <= 8192);
            assert!(row.preview_truncated);
        }
        // The same real query must expire at the unchanged 100 ms deadline.
        let mut first = true;
        assert!(matches!(
            db.history_with_clock(
                HistoryQuery {
                    limit: Some(100),
                    ..Default::default()
                },
                move || {
                    if std::mem::take(&mut first) {
                        started
                    } else {
                        started + Duration::from_millis(100)
                    }
                }
            ),
            Err(StoreError::Expired)
        ));
        db.conn
            .authorizer(None::<fn(AuthContext<'_>) -> Authorization>)
            .unwrap();
        // Both successful and interrupted queries must leave detail reads usable.
        assert_eq!(
            db.get("id-00").unwrap().unwrap()["label"]
                .as_str()
                .unwrap()
                .len(),
            40_000
        );
        assert!(db
            .history(HistoryQuery {
                limit: Some(101),
                ..Default::default()
            })
            .is_err());
    }
    #[test]
    fn retention_excludes_archived_unknown_and_tombstoned_records() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Database::create(&dir.path().join("v1.sqlite"), "/workspace").unwrap();
        for id in ["keep", "archived", "deleted"] {
            db.insert(closed_document(id)).unwrap();
        }
        db.insert(document("live")).unwrap();
        db.organize("archived", "2026-01-01T00:00:00Z", "0", "archived")
            .unwrap();
        db.begin_delete(testing_delete_request(
            "deleted",
            "2026-01-01T00:00:00Z",
            "0",
            "0",
        ))
        .unwrap();
        assert_eq!(
            expired(&db, RetentionStage::Archive, i64::MAX, 100),
            ["keep"]
        );
        assert_eq!(
            expired(&db, RetentionStage::Delete, i64::MAX, 100),
            ["archived"]
        );
    }
    #[test]
    fn retention_honors_favorite_restore_grace_and_managed_worktree_custody() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Database::create(&dir.path().join("v1.sqlite"), "/workspace").unwrap();
        let created = "2026-01-01T00:00:00Z";
        let ids = [
            "a-favorite",
            "b-restored-recently",
            "c-worktree",
            "d-restored-long-ago",
            "e-plain",
        ];
        for id in ids {
            let mut value = closed_document(id);
            value["lastActivity"] = serde_json::json!("2026-01-01T00:00:00Z");
            db.insert(value).unwrap();
        }
        let mut mutate = |id: &str, expected_revision, now: &str, intent| {
            db.apply_organization_mutation(org_parity::OrganizationMutation {
                id: id.into(),
                created_at: created.into(),
                expected_revision,
                now: now.into(),
                intent,
            })
            .unwrap();
        };
        use org_parity::OrganizationMutationIntent as Intent;
        mutate(
            "a-favorite",
            0,
            "2026-01-02T00:00:00Z",
            Intent::SetFavorited { favorited: true },
        );
        for (id, restored) in [
            ("b-restored-recently", "2026-03-01T00:00:00Z"),
            ("d-restored-long-ago", "2026-01-03T00:00:00Z"),
        ] {
            mutate(
                id,
                0,
                "2026-01-02T00:00:00Z",
                Intent::Archive { cleanup: None },
            );
            mutate(id, 1, restored, Intent::Restore);
        }
        mutate(
            "c-worktree",
            0,
            "2026-01-02T00:00:00Z",
            Intent::AttachManagedWorktree {
                worktree: super::super::tests::managed_worktree(),
            },
        );
        let before = chrono::DateTime::parse_from_rfc3339("2026-02-01T00:00:00Z")
            .unwrap()
            .timestamp_micros();
        let found = |db: &Database, limit| expired(db, RetentionStage::Archive, before, limit);
        for limit in [1, 2, 100] {
            assert_eq!(
                found(&db, limit),
                ["c-worktree", "d-restored-long-ago", "e-plain"]
            );
        }

        // An unreadable row stays protected without hiding healthy candidates.
        db.conn
            .execute_batch(
                "UPDATE organization SET restored_at='unreadable' WHERE id='d-restored-long-ago'",
            )
            .unwrap();
        assert_eq!(found(&db, 100), ["c-worktree", "e-plain"]);
        // Disagreeing favorite flags are corruption, never permission to expire.
        for favorited in [1, 0] {
            db.conn
                .execute(
                    "UPDATE sessions SET favorited=?1 WHERE id='e-plain'",
                    [favorited],
                )
                .unwrap();
            let is_found = found(&db, 100).contains(&"e-plain".into());
            assert_eq!(is_found, favorited == 0);
        }
    }
    #[test]
    fn expired_archived_sessions_exclude_favorites_kept_worktrees_and_unreadable_times() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Database::create(&dir.path().join("v1.sqlite"), "/workspace").unwrap();
        let created = "2026-01-01T00:00:00Z";
        let ids = ["favorite", "gone", "kept", "plain", "recent", "unreadable"];
        use org_parity::OrganizationMutationIntent as Intent;
        for id in ids {
            db.insert(closed_document(id)).unwrap();
            let worktree = super::super::tests::managed_worktree();
            let cleanup = |cleanup_status| Intent::UpdateManagedWorktreeCleanup {
                cleanup_status,
                cleanup_note: None,
            };
            use crate::session_archive::ManagedWorktreeCleanupStatus as Status;
            let mut intents = match id {
                "favorite" => vec![Intent::SetFavorited { favorited: true }],
                "gone" => vec![
                    Intent::AttachManagedWorktree { worktree },
                    cleanup(Status::Removed),
                ],
                "kept" => vec![
                    Intent::AttachManagedWorktree { worktree },
                    cleanup(Status::RetainedDirty),
                ],
                _ => vec![],
            };
            intents.push(Intent::Archive { cleanup: None });
            for (revision, intent) in intents.into_iter().enumerate() {
                let day = if id == "recent" { "20" } else { "02" };
                db.apply_organization_mutation(org_parity::OrganizationMutation {
                    id: id.into(),
                    created_at: created.into(),
                    expected_revision: revision as u64,
                    now: format!("2026-01-{day}T00:00:00Z"),
                    intent,
                })
                .unwrap();
            }
        }
        db.conn
            .execute_batch("UPDATE organization SET archived_at='soon' WHERE id='unreadable'")
            .unwrap();
        let before = chrono::DateTime::parse_from_rfc3339("2026-01-10T00:00:00Z")
            .unwrap()
            .timestamp_micros();
        for limit in [1, 100] {
            let found = expired(&db, RetentionStage::Delete, before, limit);
            assert_eq!(found, ["gone", "plain"]);
        }
    }

    #[test]
    fn retention_excludes_transfer_fenced_sessions_in_archive_and_delete_stages() {
        let dir = tempfile::tempdir().unwrap();
        let mut db =
            Database::create(&dir.path().join("retention-fence.sqlite"), "/workspace").unwrap();
        let created = "2026-01-01T00:00:00Z";
        db.insert(closed_document("closed-free")).unwrap();
        db.insert(closed_document("closed-fenced")).unwrap();
        db.insert(closed_document("arch-free")).unwrap();
        db.insert(closed_document("arch-fenced")).unwrap();
        for id in ["arch-free", "arch-fenced"] {
            db.apply_organization_mutation(org_parity::OrganizationMutation {
                id: id.into(),
                created_at: created.into(),
                expected_revision: 0,
                now: "2026-01-02T00:00:00Z".into(),
                intent: org_parity::OrganizationMutationIntent::Archive { cleanup: None },
            })
            .unwrap();
        }
        db.conn
            .execute_batch(
                "INSERT INTO transfer_fences (session_id, owner_session_id, role, canonical_root, fenced_at)
                 VALUES ('closed-fenced', 'succ-1', 'predecessor', NULL, NULL),
                        ('arch-fenced', 'arch-fenced', 'successor', NULL, NULL);",
            )
            .unwrap();

        let before = chrono::DateTime::parse_from_rfc3339("2026-01-10T00:00:00Z")
            .unwrap()
            .timestamp_micros();
        assert_eq!(
            expired(&db, RetentionStage::Archive, before, 100),
            ["closed-free"]
        );
        assert_eq!(
            expired(&db, RetentionStage::Delete, before, 100),
            ["arch-free"]
        );
    }
}
