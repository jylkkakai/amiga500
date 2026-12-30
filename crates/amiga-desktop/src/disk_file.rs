//! Disk images on the real computer. The original file is never written to.

use std::path::{Path, PathBuf};

use amiga_core::{Disk, Machine};

/// The disk in a drive and where it came from.
pub struct DiskFile {
    /// 0 for DF0, 1 for DF1.
    number: usize,
    path: Option<PathBuf>,
    /// All disks of the program, for swapping.
    set: Vec<PathBuf>,
    /// Where the program's save disk is, or would be.
    save_disk: Option<PathBuf>,
    write_protect: bool,
}

const SAVE_DISK: &str = " save disk.adf";

/// `games/Test.adf` is saved as `games/Test.changed.adf`. Copies and save disks
/// have no original that must stay as it is.
fn changed_path(path: &Path) -> PathBuf {
    if is_changed_copy(path) || is_save_disk(path) {
        return path.to_path_buf();
    }
    path.with_extension("changed.adf")
}

fn is_changed_copy(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name.to_string_lossy().ends_with(".changed.adf"))
}

fn is_save_disk(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name.to_string_lossy().ends_with(SAVE_DISK))
}

/// `Game A.adf` and `Game B.adf` have `Game save disk.adf`.
fn save_disk_path(set: &[PathBuf]) -> Option<PathBuf> {
    let first = set.first()?;
    let stem = first.file_stem()?.to_str()?;
    let name = if set.len() > 1 { &stem[..stem.len() - 1] } else { stem };
    Some(first.with_file_name(format!("{}{SAVE_DISK}", name.trim_end())))
}

/// Never leaves half a file: the old one is replaced only when the new one is
/// complete.
pub fn write_file(target: &Path, content: &[u8]) -> Result<(), String> {
    let partial = target.with_extension("part");
    std::fs::write(&partial, content)
        .and_then(|()| std::fs::rename(&partial, target))
        .map_err(|error| format!("cannot save {}: {error}", target.display()))
}

pub fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// Whether two paths lead to the same disk, changed or not.
fn same_disk(a: &Path, b: &Path) -> bool {
    let whole = |path: &Path| changed_path(&std::path::absolute(path).unwrap_or(path.to_path_buf()));
    whole(a) == whole(b)
}

/// Reads a disk, in its changed form if there is one.
fn read_disk(path: &Path) -> Result<Disk, String> {
    let changed = changed_path(path);
    let source = if changed.exists() { &changed } else { path };
    let describe = |error: &dyn std::fmt::Display| format!("{}: {error}", source.display());
    let adf = std::fs::read(source).map_err(|error| describe(&error))?;
    Disk::from_image(&adf).map_err(|error| describe(&error))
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

/// Puts disks of one set in their order. Windows gives files that are dropped
/// together in any order.
pub fn sort_set(disks: &mut [PathBuf]) {
    let Some(first) = disks.first() else { return };
    let set = disk_set(first, Path::exists);
    if disks.iter().all(|disk| set.contains(disk)) {
        disks.sort_by_key(|disk| set.iter().position(|other| other == disk));
    }
}

impl DiskFile {
    pub fn new(number: usize, write_protect: bool) -> DiskFile {
        DiskFile {
            number,
            path: None,
            set: Vec::new(),
            save_disk: None,
            write_protect,
        }
    }

    /// The name of the disk, and its place in the set.
    pub fn status(&self) -> String {
        let Some(path) = &self.path else {
            return "no disk".into();
        };
        let name = file_name(path);
        match self.set.iter().position(|disk| Some(disk) == self.path.as_ref()) {
            Some(index) if self.set.len() > 1 => format!("{name} ({} of {})", index + 1, self.set.len()),
            _ => name,
        }
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn first_of_set(&self) -> Option<&Path> {
        self.set.first().map(PathBuf::as_path)
    }

    pub fn save_disk(&self) -> Option<PathBuf> {
        self.save_disk.clone()
    }

    /// `other` is the disk in the other drive. Two copies of one disk would
    /// overwrite each other's changes.
    fn insert(&mut self, machine: &mut Machine, path: &Path, other: Option<&Path>) -> Result<(), String> {
        if other.is_some_and(|other| same_disk(path, other)) {
            return Err("that disk is in the other drive".into());
        }
        let mut disk = read_disk(path)?;
        disk.set_write_protected(self.write_protect);
        self.save(machine)?;
        if self.path.is_some() {
            machine.hardware.change_disk(self.number, disk);
        } else {
            machine.hardware.insert_disk(self.number, Some(disk));
        }
        self.path = Some(path.to_path_buf());
        Ok(())
    }

    /// Inserts a disk and finds the others that belong to it.
    pub fn insert_set(&mut self, machine: &mut Machine, path: &Path, other: Option<&Path>) -> Result<(), String> {
        self.insert(machine, path, other)?;
        if !self.set.iter().any(|disk| disk == path) {
            self.set = disk_set(path, Path::exists);
            self.save_disk = save_disk_path(&self.set).filter(|_| !is_save_disk(path));
            self.set.extend(self.save_disk.clone().filter(|disk| disk.exists()));
        }
        Ok(())
    }

    /// The disk of the set after the one in the drive, and the first after the
    /// last. The one in the other drive is left out.
    pub fn following_disk(&self, other: Option<&Path>) -> Option<PathBuf> {
        let current = self.set.iter().position(|disk| Some(disk) == self.path.as_ref());
        let start = current.map_or(0, |index| index + 1);
        let mut following = self.set.iter().cycle().skip(start).take(self.set.len());
        following
            .find(|disk| Some(*disk) != self.path.as_ref() && !other.is_some_and(|other| same_disk(disk, other)))
            .cloned()
    }

    pub fn next_disk(&mut self, machine: &mut Machine, other: Option<&Path>) -> Result<(), String> {
        match self.following_disk(other) {
            Some(path) => self.insert(machine, &path, other),
            None => Err("there is no other disk; drop a file on the window".into()),
        }
    }

    /// Inserts the save disk of the program. The first time, this makes one.
    /// Without a program in this drive, it is the save disk of `program`.
    pub fn insert_save_disk(
        &mut self,
        machine: &mut Machine,
        program: Option<PathBuf>,
        other: Option<&Path>,
    ) -> Result<(), String> {
        let path = self.save_disk.clone().or(program);
        let path = path.ok_or("insert the disk of a program first")?;
        if self.path.as_ref() == Some(&path) {
            return Err("the save disk is already in the drive".into());
        }
        if !path.exists() {
            write_file(&path, Disk::formatted("Save disk").adf())?;
        }
        if !self.set.contains(&path) {
            self.set.push(path.clone());
        }
        self.insert(machine, &path, other)
    }

    /// After a state was loaded: the disk called `name` is in the drive. Its file
    /// is next to the state, or where the last disk came from.
    pub fn reload(&mut self, machine: &mut Machine, name: &str, state: &Path) -> Result<(), String> {
        let folders = [Some(state), self.path.as_deref()];
        // Only a name, never a way into another folder.
        let name = Path::new(name).file_name();
        let paths = folders.map(|near| Some(near?.with_file_name(name?)));
        self.path = paths.into_iter().flatten().find(|path| path.exists());
        let Some(disk) = machine.hardware.disk_mut(self.number) else {
            return Ok(());
        };
        let Some(path) = &self.path else {
            disk.set_write_protected(true);
            return Err(format!(
                "the state is loaded, but the file of the disk in DF{} is gone, so nothing can be saved on it",
                self.number
            ));
        };
        let now = read_disk(path)?;
        if now.image() != disk.image() {
            *disk = now;
        }
        disk.set_write_protected(self.write_protect);
        Ok(())
    }

    pub fn eject(&mut self, machine: &mut Machine) -> Result<(), String> {
        self.save(machine)?;
        machine.hardware.insert_disk(self.number, None);
        self.path = None;
        Ok(())
    }

    /// Saves the disk if the Amiga has changed it.
    pub fn save(&mut self, machine: &mut Machine) -> Result<(), String> {
        let (Some(path), Some(disk)) = (&self.path, machine.hardware.disk_mut(self.number)) else {
            return Ok(());
        };
        if !disk.take_changed() {
            return Ok(());
        }
        write_file(&changed_path(path), &disk.image())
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
        let save_disk = Path::new("a/Game save disk.adf");
        assert_eq!(changed_path(save_disk), save_disk);
    }

    #[test]
    fn save_disks_are_named_after_the_program() {
        let name = |set: &[&str]| save_disk_path(&set.iter().map(PathBuf::from).collect::<Vec<_>>());
        assert_eq!(
            name(&["a/Game A.adf", "a/Game B.adf"]),
            Some("a/Game save disk.adf".into())
        );
        assert_eq!(name(&["Elite 2.adf"]), Some("Elite 2 save disk.adf".into()));
        assert_eq!(name(&[]), None);
    }
}
