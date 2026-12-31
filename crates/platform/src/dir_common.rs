//! What a directory handle does with its own system-specific operations, the same on every system.

use filecraft_model::{Entry, EntryKind, ErrorCode, FcError, FileIdentity, RawPath};

use crate::DirHandle;

impl DirHandle {
    /// Publishes the finished file `stage` under `name` without ever replacing an existing entry
    /// (`linkat`, falling back to `renameat2(RENAME_NOREPLACE)` where hard links are not
    /// supported), then removes the staging name. An existing `name` is `AlreadyExists`.
    pub fn publish_new(&self, stage: &RawPath, name: &RawPath) -> Result<(), FcError> {
        match self.link(stage, self, name) {
            Ok(()) => {
                let _ = self.unlink(stage);
                Ok(())
            }
            Err(e) if e.code == ErrorCode::AlreadyExists => Err(e),
            Err(_) => self.rename(stage, self, name, false),
        }?;
        let _ = self.sync();
        Ok(())
    }

    /// Whether entry `name` exists (`lstat`; any other error counts as existing: never assume a
    /// free name that might not be).
    pub fn exists(&self, name: &RawPath) -> bool {
        !matches!(self.stamp(name), Ok(None))
    }

    /// Removes `name` and, for a directory, everything below it, through handles only; symlinks
    /// are removed, never followed. Confined handles never enter a later mount.
    pub fn remove_tree(&self, name: &RawPath) -> Result<(), FcError> {
        if self.entry(name)?.kind != EntryKind::Dir {
            return self.unlink(name);
        }
        let dir = self.open_dir_nofollow(name)?;
        for e in dir.list()? {
            dir.remove_tree(&e.name)?;
        }
        // Windows removes a directory only when nobody has it open.
        drop(dir);
        if self.remove_empty_dir(name)? { Ok(()) } else { Err(FcError::new(ErrorCode::Io, "remove directory: something was added to it meanwhile")) }
    }

    /// Stages a new file beside `name`, lets `fill` write it, flushes it, runs `check` (e.g. "the
    /// source is unchanged") and publishes it (review P1, B3): without `replace` by `linkat`
    /// (an existing `name` is never replaced: `AlreadyExists`); with `replace`, by an atomic
    /// rename over `name`, only while `name` is still the file examined (`StaleGeneration`
    /// otherwise). Names only: nothing is ever written through a symlink. The staging file has a
    /// name `fc_atomic::sweep_temp_files` recognises (crash recovery) and is removed on failure.
    pub fn publish(
        &self,
        name: &RawPath,
        replace: Option<FileIdentity>,
        mode: u32,
        fill: &mut dyn FnMut(&mut std::fs::File) -> Result<(), FcError>,
        check: &mut dyn FnMut() -> Result<(), FcError>,
    ) -> Result<(), FcError> {
        let n = crate::names::single_name(name)?;
        let stem = String::from_utf8_lossy(n).into_owned();
        let stage = loop {
            let candidate = RawPath::from_bytes(fc_atomic::temp_name(&stem).into_bytes());
            match self.create_file(&candidate, mode) {
                Ok(f) => break (candidate, f),
                Err(e) if e.code == ErrorCode::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        };
        let (stage_name, mut file) = stage;
        let ours = crate::file_identity(&file);
        let remove_stage = || {
            if let (Ok(ours), Ok(Some(now))) = (&ours, self.stamp(&stage_name))
                && (FileIdentity { dev: now.dev, ino: now.ino }) == *ours
            {
                let _ = self.unlink(&stage_name);
            }
        };
        let result = (|| {
            fill(&mut file)?;
            file.sync_all().map_err(|e| crate::io_error(&e, "fsync"))?;
            check()?;
            match replace {
                None => match self.link(&stage_name, self, name) {
                    Ok(()) => Ok(()),
                    Err(e) if e.code == ErrorCode::AlreadyExists => Err(e),
                    // No hard links on this filesystem: a rename that never replaces.
                    Err(_) => self.rename(&stage_name, self, name, false),
                },
                Some(examined) => {
                    match self.stamp(name)? {
                        Some(now)
                            if (FileIdentity { dev: now.dev, ino: now.ino }) == examined && crate::kind_of_mode(now.mode) == EntryKind::File => {}
                        _ => return Err(FcError::new(ErrorCode::StaleGeneration, "the target was replaced after it was checked; not overwritten")),
                    }
                    self.rename(&stage_name, self, name, true)
                }
            }
        })();
        // After a link the stage is a second name of the published file; after a rename it is
        // gone. Either way, nothing of ours stays under the staging name.
        remove_stage();
        result?;
        let _ = self.sync();
        Ok(())
    }

    /// Lists entries with `lstat` semantics: symbolic links are reported, never followed.
    pub fn list(&self) -> Result<Vec<Entry>, FcError> {
        let mut all = Vec::new();
        self.list_batches(usize::MAX, |batch| {
            all.extend(batch);
            true
        })?;
        Ok(all)
    }
}
