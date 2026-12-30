//! Disk images on the real computer. The original file is never written to.

use std::path::{Path, PathBuf};

use amiga_core::{Disk, Machine};

/// The disk in the drive and where it came from.
pub struct DiskFile {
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
fn write_file(target: &Path, content: &[u8]) -> Result<(), String> {
    let partial = target.with_extension("part");
    std::fs::write(&partial, content)
        .and_then(|()| std::fs::rename(&partial, target))
        .map_err(|error| format!("cannot save {}: {error}", target.display()))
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

impl DiskFile {
    pub fn new(write_protect: bool) -> DiskFile {
        DiskFile {
            path: None,
            set: Vec::new(),
            save_disk: None,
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

    fn insert(&mut self, machine: &mut Machine, path: &Path) -> Result<(), String> {
        let mut disk = read_disk(path)?;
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
        if !self.set.iter().any(|disk| disk == path) {
            self.set = disk_set(path, Path::exists);
            self.save_disk = save_disk_path(&self.set).filter(|_| !is_save_disk(path));
            self.set.extend(self.save_disk.clone().filter(|disk| disk.exists()));
        }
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

    /// Inserts the save disk of the program. The first time, this makes one.
    pub fn insert_save_disk(&mut self, machine: &mut Machine) -> Result<(), String> {
        let path = self.save_disk.clone().ok_or("insert the disk of a program first")?;
        if self.path.as_ref() == Some(&path) {
            return Err("the save disk is already in the drive".into());
        }
        if !path.exists() {
            write_file(&path, Disk::formatted("Save disk").adf())?;
        }
        if !self.set.contains(&path) {
            self.set.push(path.clone());
        }
        self.insert(machine, &path)
    }

    /// `Game A.state` holds the state, whichever disk is in the drive.
    fn state_path(&self) -> Result<PathBuf, String> {
        let first = self.set.first().ok_or("insert the disk of a program first")?;
        Ok(first.with_extension("state"))
    }

    /// Writes the name of the disk, the end of the line, and the machine.
    pub fn save_state(&mut self, machine: &mut Machine) -> Result<(), String> {
        let target = self.state_path()?;
        self.save(machine)?;
        let name = self.path.as_ref().and_then(|path| path.file_name());
        let mut content = name.unwrap_or_default().to_string_lossy().into_owned().into_bytes();
        content.push(b'\n');
        content.extend(machine.save_state());
        write_file(&target, &content)
    }

    /// Goes back to the saved state, but not on the disk: what programs have
    /// saved there since then stays.
    pub fn load_state(&mut self, machine: &mut Machine) -> Result<(), String> {
        let source = self.state_path()?;
        if !source.exists() {
            return Err("there is no saved state yet".into());
        }
        let describe = |error: &dyn std::fmt::Display| format!("{}: {error}", source.display());
        let content = std::fs::read(&source).map_err(|error| describe(&error))?;
        let end = content.iter().position(|&byte| byte == b'\n');
        let (name, state) = content.split_at(end.ok_or_else(|| describe(&"this is not a saved state"))?);
        self.save(machine)?;
        machine.load_state(&state[1..]).map_err(|error| describe(&error))?;
        // Only a name, never a way into another folder.
        self.path = Path::new(&*String::from_utf8_lossy(name))
            .file_name()
            .map(|name| source.with_file_name(name));
        let (Some(path), Some(disk)) = (&self.path, machine.hardware.disk_mut()) else {
            return Ok(());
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
        machine.hardware.insert_disk(None);
        self.path = None;
        Ok(())
    }

    /// Saves the disk if the Amiga has changed it.
    pub fn save(&mut self, machine: &mut Machine) -> Result<(), String> {
        let (Some(path), Some(disk)) = (&self.path, machine.hardware.disk_mut()) else {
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

    /// The whole way through files, with a ROM that does nothing.
    #[test]
    fn states_and_save_disks_come_back() {
        let folder = std::env::temp_dir().join(format!("amiga500-test-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let [a, b, save_disk, state] =
            ["Game A.adf", "Game B.adf", "Game save disk.adf", "Game A.state"].map(|name| folder.join(name));
        std::fs::write(&a, Disk::formatted("A").adf()).unwrap();
        std::fs::write(&b, Disk::formatted("B").adf()).unwrap();
        // Both vectors, then a jump to itself.
        let mut rom = vec![0; 256 * 1024];
        rom[..10].copy_from_slice(&[0, 0, 0x10, 0, 0, 0xf8, 0, 8, 0x60, 0xfe]);
        let mut machine = Machine::new(&rom).unwrap();
        let mut drive = DiskFile::new(false);
        assert!(drive.save_state(&mut machine).is_err());
        assert!(drive.insert_save_disk(&mut machine).is_err());

        drive.insert_set(&mut machine, &a).unwrap();
        assert!(drive.load_state(&mut machine).is_err(), "nothing saved yet");
        machine.run_frame();
        drive.save_state(&mut machine).unwrap();
        assert!(state.exists());
        let saved = machine.save_state();

        drive.insert_save_disk(&mut machine).unwrap();
        assert_eq!(drive.set, [a.clone(), b.clone(), save_disk.clone()]);
        assert_eq!(drive.path.as_ref(), Some(&save_disk));
        assert!(drive.insert_save_disk(&mut machine).is_err());
        machine.run_frame();

        drive.load_state(&mut machine).unwrap();
        assert_eq!(drive.path.as_ref(), Some(&a));
        assert!(machine.save_state() == saved);

        // The game has saved something on the disk since then.
        std::fs::write(changed_path(&a), Disk::formatted("Newer").adf()).unwrap();
        drive.load_state(&mut machine).unwrap();
        assert!(machine.hardware.disk().unwrap().adf() == Disk::formatted("Newer").adf());

        // The next start finds the save disk.
        let mut drive = DiskFile::new(false);
        drive.insert_set(&mut machine, &b).unwrap();
        assert_eq!(drive.set, [a, b, save_disk]);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
