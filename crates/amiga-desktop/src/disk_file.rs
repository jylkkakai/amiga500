//! Disk images on the real computer. The original file is never written to.

use std::path::{Path, PathBuf};

use amiga_core::{Disk, Machine};

/// The disk in the drive and where it came from.
pub struct DiskFile {
    path: Option<PathBuf>,
    write_protect: bool,
}

/// `games/Test.adf` is saved as `games/Test.changed.adf`.
fn changed_path(path: &Path) -> PathBuf {
    if is_changed_copy(path) {
        return path.to_path_buf();
    }
    path.with_extension("changed.adf")
}

fn is_changed_copy(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name.to_string_lossy().ends_with(".changed.adf"))
}

impl DiskFile {
    pub fn new(write_protect: bool) -> DiskFile {
        DiskFile {
            path: None,
            write_protect,
        }
    }

    pub fn name(&self) -> Option<String> {
        Some(self.path.as_ref()?.file_name()?.to_string_lossy().into_owned())
    }

    /// Inserts a disk, in its changed form if there is one.
    pub fn insert(&mut self, machine: &mut Machine, path: &Path) -> Result<(), String> {
        let changed = changed_path(path);
        let source = if changed.exists() { &changed } else { path };
        let describe = |error: &dyn std::fmt::Display| format!("{}: {error}", source.display());
        let adf = std::fs::read(source).map_err(|error| describe(&error))?;
        let mut disk = Disk::from_adf(&adf).map_err(|error| describe(&error))?;
        disk.set_write_protected(self.write_protect);
        self.save(machine)?;
        machine.hardware.insert_disk(Some(disk));
        self.path = Some(path.to_path_buf());
        Ok(())
    }

    pub fn eject(&mut self, machine: &mut Machine) -> Result<(), String> {
        self.save(machine)?;
        machine.hardware.insert_disk(None);
        self.path = None;
        Ok(())
    }

    /// Saves the disk if the Amiga has changed it. The old file is replaced
    /// only when the new one is complete.
    pub fn save(&mut self, machine: &mut Machine) -> Result<(), String> {
        let (Some(path), Some(disk)) = (&self.path, machine.hardware.disk_mut()) else {
            return Ok(());
        };
        if !disk.take_changed() {
            return Ok(());
        }
        let target = changed_path(path);
        let partial = target.with_extension("part");
        std::fs::write(&partial, disk.adf())
            .and_then(|()| std::fs::rename(&partial, &target))
            .map_err(|error| format!("cannot save {}: {error}", target.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_go_to_another_file() {
        assert_eq!(changed_path(Path::new("a/Work.adf")), Path::new("a/Work.changed.adf"));
        assert_eq!(
            changed_path(Path::new("a/Work 1.3.ADF")),
            Path::new("a/Work 1.3.changed.adf")
        );
        assert_eq!(
            changed_path(Path::new("Work.changed.adf")),
            Path::new("Work.changed.adf")
        );
    }
}
