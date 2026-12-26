use super::*;
use crate::held_dir::{stamp, Stamp};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
};
pub(super) fn component(directory: &HeldDir, id: &str) -> Result<String> {
    if !valid_id(id) {
        return Err(StoreError::Invalid("invalid observation identity".into()));
    }
    let name = format!("{id}.ndjson");
    if name.len() > directory.name_limit()? {
        return Err(StoreError::TooLarge);
    }
    Ok(name)
}
pub(super) struct Pin {
    name: String,
    file: Option<File>,
    pub(super) original: Option<Stamp>,
}
impl Pin {
    pub(super) fn capture(directory: &HeldDir, name: &str) -> Result<Self> {
        let file = directory.open_file(name).map_err(reader::refused)?;
        let original = file.as_ref().map(stamp).transpose()?;
        Ok(Self {
            name: name.to_owned(),
            file,
            original,
        })
    }
    pub(super) fn verify(&self, directory: &HeldDir) -> Result<()> {
        if self.file.as_ref().map(stamp).transpose()? != self.original {
            return Err(StoreError::Conflict);
        }
        let current = Self::capture(directory, &self.name)?;
        if current.original != self.original {
            return Err(StoreError::Conflict);
        }
        Ok(())
    }
    pub(super) fn read(
        &mut self,
        directory: &HeldDir,
        index: &Index,
        budget: &mut ReadBudget,
        deadline: Option<std::time::Instant>,
    ) -> Result<Vec<u8>> {
        if let Some(deadline) = deadline {
            check_deadline(deadline)?;
        }
        budget.charge(index.len as usize)?;
        self.verify(directory)?;
        let file = self.file.as_mut().ok_or(StoreError::Conflict)?;
        file.seek(SeekFrom::Start(index.offset))?;
        let mut bytes = vec![0; index.len as usize];
        file.read_exact(&mut bytes)?;
        self.verify(directory)?;
        if let Some(deadline) = deadline {
            check_deadline(deadline)?;
        }
        Ok(bytes)
    }
}
struct Temporary<'a> {
    directory: &'a HeldDir,
    name: String,
    file: File,
    live: bool,
}
impl<'a> Temporary<'a> {
    fn create(directory: &'a HeldDir) -> Result<Self> {
        let name = format!(".observation-{}.tmp", uuid::Uuid::new_v4());
        let file = directory.create(&name)?;
        Ok(Self {
            directory,
            name,
            file,
            live: true,
        })
    }
    fn publish(mut self, target: &Pin) -> Result<Pin> {
        self.file.sync_all()?;
        target.verify(self.directory)?;
        self.directory
            .replace(&self.file, &self.name, &target.name)?;
        self.live = false;
        self.directory.file().sync_all()?;
        let pin = Pin {
            name: target.name.clone(),
            original: Some(stamp(&self.file)?),
            file: Some(self.file.try_clone()?),
        };
        pin.verify(self.directory)?;
        Ok(pin)
    }
}
impl Drop for Temporary<'_> {
    fn drop(&mut self) {
        if self.live {
            let _ = self.directory.discard(&self.file, &self.name);
        }
    }
}
pub(super) fn counter(directory: &HeldDir, pin: &Pin, value: u64) -> Result<Pin> {
    let mut temp = Temporary::create(directory)?;
    temp.file.write_all(value.to_string().as_bytes())?;
    temp.publish(pin)
}
pub(super) fn append(directory: &HeldDir, pin: &Pin, line: &[u8]) -> Result<Pin> {
    pin.verify(directory)?;
    let mut file = match pin.original {
        Some(_) => directory
            .open_append(&pin.name)?
            .ok_or(StoreError::Conflict)?,
        None => directory.create(&pin.name)?,
    };
    let before = stamp(&file)?;
    if pin.original.is_some_and(|original| original != before) {
        return Err(StoreError::Conflict);
    }
    #[cfg(test)]
    if take_fault(Fault::PartialAppend) {
        file.write_all(&line[..line.len() / 2])?;
        return Err(std::io::Error::other("injected partial append").into());
    }
    file.write_all(line)?;
    file.write_all(b"\n")?;
    file.sync_all()?;
    let after = stamp(&file)?;
    if after.len != before.len + line.len() as u64 + 1 {
        return Err(StoreError::Conflict);
    }
    let written = Pin {
        name: pin.name.clone(),
        file: Some(file),
        original: Some(after),
    };
    written.verify(directory)?;
    directory.file().sync_all()?;
    Ok(written)
}
pub(super) fn rewrite(
    directory: &HeldDir,
    pin: &mut Pin,
    indices: &[Index],
    line: Option<&[u8]>,
    session: &str,
    now: DateTime<Utc>,
    budget: &mut ReadBudget,
) -> Result<Pin> {
    let mut temp = Temporary::create(directory)?;
    for tombstones in [true, false] {
        for index in indices {
            if index.mode == Mode::Drop || (index.mode == Mode::Tombstone) != tombstones {
                continue;
            }
            let mut bytes = pin.read(directory, index, budget, None)?;
            if index.evicted {
                let record = decode_line(&bytes, session)?;
                bytes = mutation::evicted_retry(session, &record, now)?
                    .ok_or(StoreError::Corrupt)?
                    .encode()?;
            }
            temp.file.write_all(&bytes)?;
            temp.file.write_all(b"\n")?;
        }
    }
    if let Some(line) = line {
        temp.file.write_all(line)?;
        temp.file.write_all(b"\n")?;
    }
    #[cfg(test)]
    fail(Fault::BeforeRename)?;
    temp.publish(pin)
}
#[cfg(test)]
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Fault {
    AfterCounter,
    PartialAppend,
    BeforeRename,
}
#[cfg(test)]
thread_local! {pub(super) static FAIL:std::cell::Cell<Option<Fault>>=const{std::cell::Cell::new(None)};}
#[cfg(test)]
fn take_fault(stage: Fault) -> bool {
    FAIL.with(|slot| {
        if slot.get() == Some(stage) {
            slot.set(None);
            true
        } else {
            false
        }
    })
}
#[cfg(test)]
pub(super) fn fail(stage: Fault) -> Result<()> {
    if take_fault(stage) {
        Err(std::io::Error::other("injected observation failure").into())
    } else {
        Ok(())
    }
}
