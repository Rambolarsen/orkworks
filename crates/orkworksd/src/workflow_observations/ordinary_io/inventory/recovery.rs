//! Anchored tolerant recovery is unqualified. Plan all repairs from the
//! original bounded manifest before effects; only exact in-place truncation
//! may update a manifest stamp. Never treat a repaired store as strict proof.
use super::*;
use crate::workflow_observations::{
    operation::RecordPreflight, tolerant_parse_bytes, RecoveryBuilder, StoreInner,
};
use chrono::{DateTime, Utc};

impl OrdinaryIo {
    pub(in crate::workflow_observations) fn recover_tolerant(
        &self,
        now: DateTime<Utc>,
        deadline: Instant,
    ) -> io::Result<StoreInner> {
        let deadline = deadline.min(Instant::now() + crate::workflow_observations::OPERATION_BOUND);
        self.reject_sql_markers(deadline)?;
        let dir = self.directory()?;
        let mut manifest = Manifest::capture_recovery(&dir, deadline, Limits::DEFAULT)?;
        let inventory = manifest.read_files(&dir, deadline)?;
        let mut records = RecordPreflight::default();
        let mut builder = RecoveryBuilder::new(now);
        let mut repairs = Vec::new();
        let mut segments = inventory.segments.into_iter();
        let mut counter_stamp = None;

        for (index, file) in manifest.files.iter().enumerate() {
            check(deadline)?;
            let Kind::Segment(session) = &file.kind else {
                counter_stamp = Some(file.original);
                continue;
            };
            let (identity, mut raw) = segments
                .next()
                .ok_or_else(|| invalid("incomplete recovery inventory"))?;
            if &identity != session {
                return Err(invalid("recovery segment differs from original inventory"));
            }
            // Same lexical reserved-record guard and line budget as legacy
            // preflight, including malformed interior and final chunks.
            for line in raw.split_inclusive(|byte| *byte == b'\n') {
                check(deadline)?;
                records.inspect(line)?;
            }
            let parsed = tolerant_parse_bytes(&raw, session, || check(deadline))?;
            if let Some(length) = parsed.crash_tail_valid_len {
                let length = usize::try_from(length).map_err(io::Error::other)?;
                if length >= raw.len() {
                    return Err(invalid("invalid planned recovery prefix"));
                }
                raw.truncate(length);
                repairs.push((index, raw));
            }
            builder.ingest(identity, parsed);
        }
        if segments.next().is_some() {
            return Err(invalid("unmatched recovery inventory segment"));
        }
        // String decoding deliberately matches the legacy read_to_string
        // semantics (invalid UTF-8 is a read error, not malformed text).
        let counter = inventory
            .counter
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
            .and_then(|raw| String::from_utf8(raw).map_err(io::Error::other));
        let candidate = builder.finish(counter);

        #[cfg(test)]
        run_hook(&AFTER_RECOVERY_PLAN);
        manifest.verify(&dir, deadline)?;
        self.reject_sql_markers(deadline)?;

        for (index, prefix) in repairs {
            #[cfg(test)]
            run_hook(&BEFORE_RECOVERY_TRUNCATE);
            manifest.check_directory(&dir, deadline)?;
            verify(&dir, c"sequence", counter_stamp)?;
            self.reject_sql_markers(deadline)?;
            let file = &mut manifest.files[index];
            let prior = file.original;
            let published =
                truncate_at(&dir, &file.name, prefix.len() as u64, Some(prior), || {
                    self.reject_sql_markers(deadline)
                })?;
            #[cfg(test)]
            run_hook(&AFTER_RECOVERY_TRUNCATE);
            if (
                published.identity,
                published.mode,
                published.uid,
                published.gid,
            ) != (prior.identity, prior.mode, prior.uid, prior.gid)
                || read_checked(
                    &dir,
                    &file.name,
                    Limits::DEFAULT.segment_bytes,
                    Some(published),
                    Some(&|| check(deadline)),
                )? != prefix
            {
                return Err(invalid("settled recovery prefix changed"));
            }
            // In-place truncate preserves the directory stamp. Do not capture
            // a new manifest or re-baseline any other entry/counter.
            file.original = published;
            file.bytes = prefix.len();
            self.reject_sql_markers(deadline)?;
        }

        manifest.verify(&dir, deadline)?;
        verify(&dir, c"sequence", counter_stamp)?;
        self.reject_sql_markers(deadline)?;
        Ok(candidate)
    }
}

#[cfg(test)]
thread_local! {
    pub(in crate::workflow_observations) static AFTER_RECOVERY_PLAN: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = std::cell::RefCell::new(None);
    pub(in crate::workflow_observations) static BEFORE_RECOVERY_TRUNCATE: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = std::cell::RefCell::new(None);
    pub(in crate::workflow_observations) static AFTER_RECOVERY_TRUNCATE: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = std::cell::RefCell::new(None);
}

#[cfg(test)]
fn run_hook(key: &'static std::thread::LocalKey<std::cell::RefCell<Option<Box<dyn FnOnce()>>>>) {
    key.with(|hook| {
        let callback = hook.borrow_mut().take();
        if let Some(callback) = callback {
            callback();
        }
    });
}
