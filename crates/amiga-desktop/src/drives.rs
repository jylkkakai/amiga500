//! The disk drives and their files. DF1 is only there if the user wants it, as
//! it takes memory from the programs that find it.

use std::path::{Path, PathBuf};

use amiga_core::Machine;

use crate::disk_file::{file_name, sort_set, write_file, DiskFile};

/// What the menu shows about a drive.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DriveInfo {
    /// The name of the disk, and its place among those of the program.
    pub status: Option<String>,
    pub path: Option<PathBuf>,
    /// The disk that `next_disk` would insert.
    pub next: Option<String>,
}

pub struct Drives {
    files: [DiskFile; 2],
    /// The drive that the user changes disks in.
    active: usize,
    second: bool,
}

impl Drives {
    pub fn new(write_protect: bool) -> Drives {
        Drives {
            files: [0, 1].map(|number| DiskFile::new(number, write_protect)),
            active: 0,
            second: false,
        }
    }

    /// The disk in the active drive.
    pub fn status(&self) -> String {
        let status = self.files[self.active].status();
        if self.second {
            format!("DF{}: {status}", self.active)
        } else {
            status
        }
    }

    pub fn info(&self, number: usize) -> DriveInfo {
        let drive = &self.files[number];
        let path = drive.path().map(Path::to_path_buf);
        DriveInfo {
            status: path.is_some().then(|| drive.status()),
            path,
            next: drive
                .following_disk(self.files[1 - number].path())
                .map(|disk| file_name(&disk)),
        }
    }

    pub fn has_second(&self) -> bool {
        self.second
    }

    pub fn has_state(&self) -> bool {
        self.state_path().is_ok_and(|path| path.exists())
    }

    /// Does something in a given drive, or in the active one for `None`. The menu
    /// names a drive, and does not change which one is active.
    pub fn with<T>(
        &mut self,
        machine: &mut Machine,
        number: Option<usize>,
        action: impl FnOnce(&mut Drives, &mut Machine) -> T,
    ) -> T {
        let Some(number) = number else {
            return action(self, machine);
        };
        if number == 1 && !self.second {
            self.connect_second(machine);
        }
        let active = std::mem::replace(&mut self.active, number);
        let result = action(self, machine);
        self.active = active;
        result
    }

    /// The active drive, and the disk in the other one, which cannot be in both.
    fn active(&mut self) -> (&mut DiskFile, Option<PathBuf>) {
        let other = self.files[1 - self.active].path().map(Path::to_path_buf);
        (&mut self.files[self.active], other)
    }

    pub fn connect_second(&mut self, machine: &mut Machine) {
        machine.hardware.connect_second_drive();
        self.second = true;
    }

    /// Changes the active drive. If that connects the second drive, the next
    /// disk of the program goes into it.
    pub fn select(&mut self, machine: &mut Machine, number: usize) -> Result<(), String> {
        self.active = number;
        if number == 0 || self.second {
            return Ok(());
        }
        self.connect_second(machine);
        match self.files[0].following_disk(None) {
            Some(path) => self.insert_set(machine, &path),
            None => Ok(()),
        }
    }

    pub fn insert_set(&mut self, machine: &mut Machine, path: &Path) -> Result<(), String> {
        let (drive, other) = self.active();
        drive.insert_set(machine, path, other.as_deref())
    }

    /// One disk goes into the active drive. Two go into both drives; more are
    /// only for disks of one program, which come later. If there was no disk, the
    /// computer starts again, as it only looks for DF1 then.
    pub fn insert_all(&mut self, machine: &mut Machine, mut paths: Vec<PathBuf>) -> Result<(), String> {
        sort_set(&mut paths);
        let [first, second, ..] = &paths[..] else {
            return paths.first().map_or(Ok(()), |path| self.insert_set(machine, path));
        };
        let was_empty = self.files[0].path().is_none();
        self.connect_second(machine);
        // Either of them may be in the other drive now.
        for drive in &mut self.files {
            drive.eject(machine)?;
        }
        for (number, path) in [first, second].into_iter().enumerate() {
            self.active = number;
            self.insert_set(machine, path)?;
        }
        self.active = 0;
        if was_empty {
            machine.reset();
        }
        Ok(())
    }

    pub fn next_disk(&mut self, machine: &mut Machine) -> Result<(), String> {
        let (drive, other) = self.active();
        drive.next_disk(machine, other.as_deref())
    }

    pub fn insert_save_disk(&mut self, machine: &mut Machine) -> Result<(), String> {
        let program = self.files[0].save_disk();
        let (drive, other) = self.active();
        drive.insert_save_disk(machine, program, other.as_deref())
    }

    pub fn eject(&mut self, machine: &mut Machine) -> Result<(), String> {
        self.files[self.active].eject(machine)
    }

    /// Saves the disks that the Amiga has changed.
    pub fn save(&mut self, machine: &mut Machine) -> Result<(), String> {
        let [first, second] = &mut self.files;
        first.save(machine).and(second.save(machine))
    }

    /// Saves the disks in drives that have come to rest.
    pub fn save_at_rest(&mut self, machine: &mut Machine) -> Result<(), String> {
        for (number, drive) in self.files.iter_mut().enumerate() {
            if !machine.hardware.drive_led(number) {
                drive.save(machine)?;
            }
        }
        Ok(())
    }

    /// `Game A.state` holds the state, whichever disk is in the drive.
    fn state_path(&self) -> Result<PathBuf, String> {
        let first = self.files[0].first_of_set();
        Ok(first
            .ok_or("insert the disk of a program first")?
            .with_extension("state"))
    }

    /// Writes the names of the disks, the end of the line, and the machine. The
    /// name in DF1 comes after a slash, which no name contains.
    pub fn save_state(&mut self, machine: &mut Machine) -> Result<(), String> {
        let target = self.state_path()?;
        self.save(machine)?;
        let mut line = self.files[0].path().map(file_name).unwrap_or_default();
        if self.second {
            line.push('/');
            line += &self.files[1].path().map(file_name).unwrap_or_default();
        }
        line.push('\n');
        let mut content = line.into_bytes();
        content.extend(machine.save_state());
        write_file(&target, &content)
    }

    /// Goes back to the saved state, but not on the disks: what programs have
    /// saved there since then stays.
    pub fn load_state(&mut self, machine: &mut Machine) -> Result<(), String> {
        let source = self.state_path()?;
        if !source.exists() {
            return Err("there is no saved state yet".into());
        }
        let describe = |error: &dyn std::fmt::Display| format!("{}: {error}", source.display());
        let content = std::fs::read(&source).map_err(|error| describe(&error))?;
        let end = content.iter().position(|&byte| byte == b'\n');
        let (line, state) = content.split_at(end.ok_or_else(|| describe(&"this is not a saved state"))?);
        self.save(machine)?;
        machine.load_state(&state[1..]).map_err(|error| describe(&error))?;
        self.second = machine.hardware.has_second_drive();
        if !self.second {
            self.active = 0;
        }
        let line = String::from_utf8_lossy(line);
        let (first, second) = line.split_once('/').unwrap_or((&line, ""));
        let [df0, df1] = &mut self.files;
        df0.reload(machine, first, &source)
            .and(df1.reload(machine, second, &source))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use amiga_core::Disk;

    /// A folder with some disks, and a machine whose ROM does nothing.
    struct Setup {
        folder: PathBuf,
        machine: Machine,
        drives: Drives,
    }

    impl Setup {
        fn new(name: &str, disks: &[&str]) -> Setup {
            let folder = std::env::temp_dir().join(format!("amiga500-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&folder).unwrap();
            for disk in disks {
                std::fs::write(folder.join(disk), Disk::formatted(disk).adf()).unwrap();
            }
            // Both vectors, then a jump to itself.
            let mut rom = vec![0; 256 * 1024];
            rom[..10].copy_from_slice(&[0, 0, 0x10, 0, 0, 0xf8, 0, 8, 0x60, 0xfe]);
            Setup {
                folder,
                machine: Machine::new(&rom).unwrap(),
                drives: Drives::new(false),
            }
        }

        fn insert(&mut self, name: &str) -> Result<(), String> {
            self.drives.insert_set(&mut self.machine, &self.folder.join(name))
        }

        fn select(&mut self, number: usize) {
            self.drives.select(&mut self.machine, number).unwrap();
        }

        fn next(&mut self) -> Result<(), String> {
            self.drives.next_disk(&mut self.machine)
        }

        /// The names of the disks in both drives.
        fn disks(&self) -> [String; 2] {
            [0, 1].map(|number| self.drives.files[number].path().map(file_name).unwrap_or_default())
        }

        fn same_content(&mut self, number: usize, name: &str) -> bool {
            let disk = self.machine.hardware.disk_mut(number).unwrap();
            disk.adf() == Disk::formatted(name).adf()
        }
    }

    impl Drop for Setup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.folder);
        }
    }

    #[test]
    fn states_and_save_disks_come_back() {
        let mut setup = Setup::new("states", &["Game A.adf", "Game B.adf"]);
        let Setup { machine, drives, .. } = &mut setup;
        assert!(drives.save_state(machine).is_err());
        assert!(drives.insert_save_disk(machine).is_err());

        setup.insert("Game A.adf").unwrap();
        let Setup {
            machine,
            drives,
            folder,
        } = &mut setup;
        assert!(drives.load_state(machine).is_err(), "nothing saved yet");
        machine.run_frame();
        drives.save_state(machine).unwrap();
        assert!(folder.join("Game A.state").exists());
        let saved = machine.save_state();

        drives.insert_save_disk(machine).unwrap();
        assert!(drives.insert_save_disk(machine).is_err());
        machine.run_frame();
        assert_eq!(setup.disks()[0], "Game save disk.adf");

        let Setup {
            machine,
            drives,
            folder,
        } = &mut setup;
        drives.load_state(machine).unwrap();
        assert!(machine.save_state() == saved);

        // The game has saved something on the disk since then.
        std::fs::write(folder.join("Game A.changed.adf"), Disk::formatted("Newer").adf()).unwrap();
        drives.load_state(machine).unwrap();
        assert_eq!(setup.disks()[0], "Game A.adf");
        assert!(setup.same_content(0, "Newer"));

        // The next start finds the save disk.
        setup.drives = Drives::new(false);
        setup.insert("Game B.adf").unwrap();
        for name in ["Game save disk.adf", "Game A.adf", "Game B.adf"] {
            setup.next().unwrap();
            assert_eq!(setup.disks()[0], name);
        }
    }

    #[test]
    fn second_drive_takes_the_next_disk() {
        let mut setup = Setup::new("second", &["Game A.adf", "Game B.adf", "Game C.adf"]);
        setup.insert("Game A.adf").unwrap();
        assert_eq!(setup.drives.status(), "Game A.adf (1 of 3)");
        setup.select(1);
        assert_eq!(setup.drives.status(), "DF1: Game B.adf (2 of 3)");
        assert!(setup.same_content(0, "Game A.adf") && setup.same_content(1, "Game B.adf"));

        // The disk in the other drive is left out.
        for name in ["Game C.adf", "Game B.adf"] {
            setup.next().unwrap();
            assert_eq!(setup.disks(), ["Game A.adf", name]);
        }
        assert!(setup.insert("Game A.adf").is_err());
        assert_eq!(setup.disks(), ["Game A.adf", "Game B.adf"]);
        setup.select(0);
        setup.next().unwrap();
        assert_eq!(setup.disks(), ["Game C.adf", "Game B.adf"]);

        // Only the first time.
        setup.select(1);
        setup.drives.eject(&mut setup.machine).unwrap();
        setup.select(0);
        setup.select(1);
        assert_eq!(setup.disks(), ["Game C.adf", ""]);
        // The save disk belongs to the program in DF0.
        setup.drives.insert_save_disk(&mut setup.machine).unwrap();
        assert_eq!(setup.disks(), ["Game C.adf", "Game save disk.adf"]);
    }

    #[test]
    fn two_disks_at_once_go_into_both_drives() {
        let mut setup = Setup::new("pair", &["Game A.adf", "Game B.adf", "Game C.adf", "Other.adf"]);
        let mut insert = |names: &[&str]| {
            let paths = names.iter().map(|name| setup.folder.join(name)).collect();
            setup.drives.insert_all(&mut setup.machine, paths).unwrap();
            let both = [0, 1].map(|number| setup.machine.hardware.disk(number).is_some());
            assert_eq!(both, [true, true], "at once, not after a disk change");
            setup.disks()
        };
        assert_eq!(insert(&["Game B.adf", "Game A.adf"]), ["Game A.adf", "Game B.adf"]);
        assert_eq!(
            insert(&["Game C.adf", "Game B.adf", "Game A.adf"]),
            ["Game A.adf", "Game B.adf"]
        );
        assert_eq!(insert(&["Other.adf", "Game A.adf"]), ["Other.adf", "Game A.adf"]);
        assert_eq!(setup.drives.status(), "DF0: Other.adf");
    }

    #[test]
    fn states_know_both_drives() {
        let mut setup = Setup::new("both", &["Game A.adf", "Game B.adf", "Other.adf"]);
        setup.insert("Game A.adf").unwrap();
        setup.drives.save_state(&mut setup.machine).unwrap();
        let state = setup.folder.join("Game A.state");
        let one_drive = std::fs::read(&state).unwrap();
        setup.select(1);
        setup.drives.save_state(&mut setup.machine).unwrap();
        setup.insert("Other.adf").unwrap();
        setup.drives.load_state(&mut setup.machine).unwrap();
        assert_eq!(setup.disks(), ["Game A.adf", "Game B.adf"]);
        assert!(setup.same_content(1, "Game B.adf"));

        std::fs::write(&state, one_drive).unwrap();
        setup.drives.load_state(&mut setup.machine).unwrap();
        assert_eq!(setup.disks(), ["Game A.adf", ""]);
        assert_eq!(setup.drives.status(), "Game A.adf (1 of 2)");
        assert!(!setup.machine.hardware.has_second_drive());
    }

    #[test]
    fn the_menu_can_use_both_drives() {
        let mut setup = Setup::new("menu", &["Game A.adf", "Game B.adf", "Game C.adf"]);
        setup.insert("Game A.adf").unwrap();
        assert!(!setup.drives.has_state());
        setup.drives.save_state(&mut setup.machine).unwrap();
        assert!(setup.drives.has_state());
        let path = setup.folder.join("Game B.adf");
        let Setup { machine, drives, .. } = &mut setup;
        let insert = |drives: &mut Drives, machine: &mut Machine| drives.insert_set(machine, &path);
        drives.with(machine, Some(1), insert).unwrap();
        assert!(drives.with(machine, Some(0), insert).is_err(), "in the other drive");
        assert!(drives.has_second() && machine.hardware.has_second_drive());
        assert_eq!(drives.status(), "DF0: Game A.adf (1 of 3)", "still the active one");
        let info = drives.info(1);
        assert_eq!(info.status.as_deref(), Some("Game B.adf (2 of 3)"));
        assert_eq!(info.next.as_deref(), Some("Game C.adf"));
        assert_eq!(setup.disks(), ["Game A.adf", "Game B.adf"]);
    }

    /// A disk from another folder cannot be found again: it stays as it was in
    /// the state, and cannot be written to.
    #[test]
    fn states_keep_a_disk_whose_file_is_gone() {
        let mut setup = Setup::new("gone", &["Game A.adf", "Other.adf"]);
        setup.insert("Game A.adf").unwrap();
        setup.select(1);
        setup.insert("Other.adf").unwrap();
        setup.drives.save_state(&mut setup.machine).unwrap();
        std::fs::remove_file(setup.folder.join("Other.adf")).unwrap();
        setup.drives.eject(&mut setup.machine).unwrap();
        assert!(setup.drives.load_state(&mut setup.machine).is_err());
        assert_eq!(setup.disks(), ["Game A.adf", ""]);
        assert!(setup.same_content(1, "Other.adf"));
        assert!(setup.machine.hardware.disk(1).unwrap().write_protected());
    }
}
