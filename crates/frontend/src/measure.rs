//! Ctrl+Space: the size of a directory, or what an archive holds once unpacked.

use filecraft_engine::{Measure, Measured, archive_format, is_parent_row};
use filecraft_model::{Entry, EntryKind, Location, RawPath};

use crate::state::{Frontend, format_size};

pub(crate) struct Measurement {
    /// The directory the entry is in, and its name (`None`: that directory itself, on "..").
    parent: Location,
    name: Option<RawPath>,
    label: String,
    archive: bool,
    job: Option<Measure>,
    done: Option<Measured>,
}

impl Frontend {
    /// The selected directories and archives, or the one under the cursor. Again on an entry
    /// still being measured stops it.
    pub(crate) fn measure_at_cursor(&mut self) {
        let side = self.active();
        let tab = self.tab(side);
        let Some(parent) = tab.location.clone() else { return };
        let mut targets: Vec<Entry> = tab.selected();
        if targets.is_empty() {
            targets.extend(self.cursor_entry());
        }
        let mut wanted = false;
        for e in targets {
            let up = is_parent_row(&e.name);
            let archive = !up && e.kind == EntryKind::File && archive_format(e.name.as_bytes());
            if !up && !archive && e.kind != EntryKind::Dir {
                continue;
            }
            wanted = true;
            let name = (!up).then(|| e.name.clone());
            if let Some(i) = self.measurements.iter().position(|m| m.parent == parent && m.name == name)
                && self.measurements.remove(i).job.is_some()
            {
                self.status = Some("Size calculation stopped".into());
                continue;
            }
            let loc = match &name {
                Some(n) => self.engine().child_location(&parent, n),
                None => Ok(parent.clone()),
            };
            match loc.and_then(|l| self.engine().measure(l, archive)) {
                Ok(job) => {
                    let label = if up { "this directory".to_owned() } else { e.name.display_lossy() };
                    self.status = Some(format!("Calculating the size of {label}…"));
                    self.measurements.push(Measurement { parent: parent.clone(), name, label, archive, job: Some(job), done: None });
                }
                Err(err) => self.status = Some(err.message),
            }
        }
        if !wanted {
            self.status = Some("Ctrl+Space measures a directory or an archive".into());
        }
    }

    /// Takes finished totals and forgets those of directories no panel shows any more.
    pub(crate) fn poll_measurements(&mut self) -> bool {
        if self.measurements.is_empty() {
            return false;
        }
        let shown = [self.tab(0).location.clone(), self.tab(1).location.clone()];
        self.measurements.retain(|m| shown.iter().flatten().any(|l| *l == m.parent));
        let mut changed = false;
        let mut failed = Vec::new();
        for (i, m) in self.measurements.iter_mut().enumerate() {
            let Some(r) = m.job.as_ref().and_then(Measure::result) else { continue };
            changed = true;
            m.job = None;
            match r {
                Ok(t) => {
                    let least = if t.partial { "at least " } else { "" };
                    let unpacked = if m.archive { " unpacked" } else { "" };
                    self.status = Some(format!("{}: {least}{} B{unpacked}, {} files", m.label, format_size(t.bytes), t.files));
                    m.done = Some(t);
                }
                Err(e) => {
                    self.status = Some(format!("{}: {}", m.label, e.message));
                    failed.push(i);
                }
            }
        }
        for i in failed.into_iter().rev() {
            self.measurements.remove(i);
        }
        changed
    }

    /// For the size column of a directory: `None` not asked, `Some(None)` still counting.
    pub fn measured(&self, side: usize, name: &RawPath) -> Option<Option<Measured>> {
        let parent = self.tab(side).location.as_ref()?;
        let up = is_parent_row(name);
        self.measurements.iter().find(|m| m.parent == *parent && if up { m.name.is_none() } else { m.name.as_ref() == Some(name) }).map(|m| m.done)
    }

    /// The text of a directory's size cell of `width` cells, when it was asked for.
    pub fn measured_cell(&self, side: usize, name: &RawPath, width: usize) -> Option<String> {
        Some(match self.measured(side, name)? {
            None => "…".to_owned(),
            Some(t) if t.partial => format!("≥{}", crate::state::fit_size(t.bytes, width.saturating_sub(1))),
            Some(t) => crate::state::fit_size(t.bytes, width),
        })
    }

    /// Whether a size is still being counted (the host then looks again soon).
    pub fn measuring(&self) -> bool {
        self.measurements.iter().any(|m| m.job.is_some())
    }
}
