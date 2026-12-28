//! Disk images on the real computer. The original file is never written to.

use std::path::{Path, PathBuf};

use amiga_core::{Disk, Machine};

/// The disk in the drive and where it came from.
pub struct DiskFile {
    path: Option<PathBuf>,
    /// All disks of the program, for swapping.
    set: Vec<PathBuf>,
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

/// The disks that belong together because their names differ only in a last
/// letter or digit: `Game A.adf`, `Game B.adf` and so on.
fn disk_set(path: &Path, exists: impl Fn(&Path) -> bool) -> Vec<PathBuf> {
    let alone = vec![path.to_path_buf()];
    let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
        return alone;
    };
    let mut start = stem.chars();
    let first = match start.next_back() {
        Some('A'..='Z') => 'A',
        Some('a'..='z') => 'a',
        Some('0'..='9') => '1',
        _ => return alone,
    };
    let start = start.as_str();
    if start.is_empty() || start.ends_with(|c: char| c.is_ascii_alphanumeric()) {
        return alone;
    }
    let extension = path.extension().unwrap_or_default().to_string_lossy();
    let set: Vec<PathBuf> = (first..)
        .take(9)
        .map(|last| path.with_file_name(format!("{start}{last}.{extension}")))
        .take_while(|disk| exists(disk))
        .collect();
    if set.iter().any(|disk| disk == path) {
        set
    } else {
        alone
    }
}

impl DiskFile {
    pub fn new(write_protect: bool) -> DiskFile {
        DiskFile {
            path: None,
            set: Vec::new(),
            write_protect,
        }
    }

    /// The name of the disk, and its place in the set.
    pub fn status(&self) -> String {
        let Some(name) = self.path.as_ref().and_then(|path| path.file_name()) else {
            return "no disk".into();
        };
        let name = name.to_string_lossy();
        match self.set.iter().position(|disk| Some(disk) == self.path.as_ref()) {
            Some(index) if self.set.len() > 1 => format!("{name} ({} of {})", index + 1, self.set.len()),
            _ => name.into_owned(),
        }
    }

    /// Inserts a disk, in its changed form if there is one.
    fn insert(&mut self, machine: &mut Machine, path: &Path) -> Result<(), String> {
        let changed = changed_path(path);
        let source = if changed.exists() { &changed } else { path };
        let describe = |error: &dyn std::fmt::Display| format!("{}: {error}", source.display());
        let adf = std::fs::read(source).map_err(|error| describe(&error))?;
        let mut disk = Disk::from_adf(&adf).map_err(|error| describe(&error))?;
        disk.set_write_protected(self.write_protect);
        self.save(machine)?;
        if self.path.is_some() {
            machine.hardware.change_disk(disk);
        } else {
            machine.hardware.insert_disk(Some(disk));
        }
        self.path = Some(path.to_path_buf());
        Ok(())
    }

    /// Inserts a disk and finds the others that belong to it.
    pub fn insert_set(&mut self, machine: &mut Machine, path: &Path) -> Result<(), String> {
        self.insert(machine, path)?;
        self.set = disk_set(path, Path::exists);
        Ok(())
    }

    /// Changes to the next disk of the set, and from the last to the first.
    pub fn next_disk(&mut self, machine: &mut Machine) -> Result<(), String> {
        let current = self.set.iter().position(|disk| Some(disk) == self.path.as_ref());
        let next = current.map_or(0, |index| (index + 1) % self.set.len());
        match self.set.get(next).cloned() {
            Some(path) if current != Some(next) => self.insert(machine, &path),
            Some(_) => Err("there is no other disk; drop a file on the window".into()),
            None => Err("no disk to insert; drop a file on the window".into()),
        }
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
    fn finds_the_disks_of_a_set() {
        let files = [
            "Game A.adf",
            "Game B.adf",
            "Game C.adf",
            "Game E.adf",
            "Game 2.adf",
            "ALPHA.adf",
        ];
        let set = |name: &str| disk_set(Path::new(name), |path| files.contains(&path.to_str().unwrap()));
        let abc = ["Game A.adf", "Game B.adf", "Game C.adf"].map(PathBuf::from);
        assert_eq!(set("Game A.adf"), abc);
        assert_eq!(set("Game C.adf"), abc);
        for alone in ["Game E.adf", "Game 2.adf", "ALPHA.adf"] {
            assert_eq!(set(alone), [PathBuf::from(alone)]);
        }
    }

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
