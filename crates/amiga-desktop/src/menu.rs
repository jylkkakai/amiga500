//! The menu over the picture. It knows nothing of the window or the emulator: it
//! gets keys and clicks, and returns what the user wants.

use std::path::{Path, PathBuf};

use crate::canvas::{Canvas, LETTER};
use crate::drives::DriveInfo;
use crate::settings::{Settings, MAX_VOLUME};

// The colours of Workbench 1.3.
const BLUE: u32 = 0x0055aa;
const WHITE: u32 = 0xffffff;
const BLACK: u32 = 0x000022;
const ORANGE: u32 = 0xff8800;

const PANEL: [usize; 2] = [72, 36];
const PANEL_SIZE: [usize; 2] = [608, 500];
const LEFT: usize = PANEL[0] + 16;
/// Letters in a line.
const COLUMNS: usize = 72;
const TITLE_Y: usize = PANEL[1] + 12;
const ROWS_Y: usize = PANEL[1] + 44;
const ROW_HEIGHT: usize = 22;
/// Rows that are visible together.
const ROWS: usize = 18;
const NOTICE_Y: usize = PANEL[1] + 448;
const HINT_Y: usize = PANEL[1] + 474;
/// The name of the folder around the one that is shown.
const ABOVE: &str = "..";
/// Letters for a setting with an arrow on each side.
const SETTING: usize = 12;

const KEYS: [&str; 15] = [
    "F12               open or close this menu, and get the mouse back",
    "click             give the mouse to the Amiga",
    "arrows            joystick",
    "right Ctrl        joystick button",
    "Windows, Menu     left and right Amiga key",
    "Page Up, Down     the same",
    "End               next disk, for disks named Game A, Game B...",
    "F11               eject the disk",
    "",
    "Hold F12 and press:",
    "S                 save the state",
    "L                 load the state",
    "D                 insert the save disk",
    "2                 let End, F11 and dropped files use drive DF1",
    "1                 use drive DF0 again",
];

/// What the emulator tells the menu.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info {
    pub drives: [DriveInfo; 2],
    pub second_drive: bool,
    /// There is a saved state of this program.
    pub has_state: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MenuKey {
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    Home,
    End,
    Enter,
    /// To the page before.
    Back,
    /// To the folder around this one.
    Parent,
    Letter(char),
}

/// What the user wants.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Close,
    Quit,
    Insert(usize, PathBuf),
    NextDisk(usize),
    SaveDisk(usize),
    Eject(usize),
    ConnectSecondDrive,
    SaveState,
    LoadState,
    Restart,
    Change(Settings),
}

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Main,
    Drive(usize),
    Settings,
    Keys,
}

#[derive(Clone, Debug, PartialEq)]
enum Item {
    /// Only text.
    Nothing,
    Do(Action),
    OpenDrive(usize),
    OpenSettings,
    OpenKeys,
    Back,
    /// `None` is the list of the drives of a Windows computer.
    Folder(Option<PathBuf>),
    MouseSpeed,
    Volume,
}

#[derive(Clone)]
struct Row {
    text: String,
    value: String,
    item: Item,
}

fn row(text: impl Into<String>, value: impl Into<String>, item: Item) -> Row {
    Row {
        text: text.into(),
        value: value.into(),
        item,
    }
}

pub struct Menu {
    page: Page,
    cursor: usize,
    /// The first visible row.
    top: usize,
    /// The folder on the page of a drive, and what is in it.
    folder: Option<PathBuf>,
    files: Vec<Row>,
    /// Chosen once, and only done if it is chosen again.
    unsure: Option<Action>,
    /// Where to look for disks first.
    disks: PathBuf,
    settings: Settings,
    info: Info,
}

/// Leaves out the middle of a text that is too long: the end of a file name tells
/// which disk it is.
fn shorten(text: &str, limit: usize) -> String {
    let letters: Vec<char> = text.chars().collect();
    if letters.len() <= limit {
        return text.into();
    }
    let kept = limit.saturating_sub(3);
    let start = letters[..kept.div_ceil(2)].iter();
    let end = letters[letters.len() - kept / 2..].iter();
    start.chain(['.'; 3].iter()).chain(end).collect()
}

fn name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// The folders and the disks in a folder. A changed copy is left out if the
/// original is there, which stands for both.
fn read_folder(folder: &Path) -> Result<[Vec<PathBuf>; 2], std::io::Error> {
    let (mut folders, mut disks) = (Vec::new(), Vec::new());
    for entry in std::fs::read_dir(folder)?.flatten() {
        let path = entry.path();
        let lower = name(&path).to_lowercase();
        if path.is_dir() {
            if !lower.starts_with(['.', '$']) {
                folders.push(path);
            }
        } else if lower.ends_with(".adf") || lower.ends_with(".dms") {
            disks.push(path);
        }
    }
    let original = |disk: &Path| {
        let stem = name(disk).strip_suffix(".changed.adf")?.to_lowercase();
        disks
            .iter()
            .any(|other| {
                [".adf", ".dms"]
                    .map(|end| stem.clone() + end)
                    .contains(&name(other).to_lowercase())
            })
            .then_some(())
    };
    let mut disks: Vec<PathBuf> = disks.iter().filter(|disk| original(disk).is_none()).cloned().collect();
    for list in [&mut folders, &mut disks] {
        list.sort_by_key(|path| name(path).to_lowercase());
    }
    Ok([folders, disks])
}

fn roots() -> Vec<PathBuf> {
    ('A'..='Z')
        .map(|letter| PathBuf::from(format!("{letter}:\\")))
        .filter(|root| root.exists())
        .collect()
}

impl Menu {
    pub fn new(disks: PathBuf, settings: Settings) -> Menu {
        Menu {
            page: Page::Main,
            cursor: 0,
            top: 0,
            folder: None,
            files: Vec::new(),
            unsure: None,
            disks,
            settings,
            info: Info::default(),
        }
    }

    pub fn open(&mut self) {
        self.show(Page::Main);
    }

    /// Returns whether this changes the menu.
    pub fn set_info(&mut self, info: &Info) -> bool {
        if self.info == *info {
            return false;
        }
        self.info = info.clone();
        self.move_to(self.cursor);
        true
    }

    fn show(&mut self, page: Page) {
        self.page = page;
        self.unsure = None;
        self.top = 0;
        self.cursor = 0;
        self.move_to(0);
    }

    fn rows(&self) -> Vec<Row> {
        let act = |text: &str, value: &str, action: Action| {
            let unsure = self.unsure.as_ref() == Some(&action);
            let value = if unsure { "sure? choose it again" } else { value };
            row(text, value, Item::Do(action))
        };
        match self.page {
            Page::Main => {
                let disk = |number: usize| match &self.info.drives[number].status {
                    _ if number == 1 && !self.info.second_drive => "not connected",
                    Some(status) => status,
                    None => "no disk",
                };
                let state = if self.info.has_state { "" } else { "none yet" };
                vec![
                    act("Continue", "", Action::Close),
                    row("Disk in DF0", disk(0), Item::OpenDrive(0)),
                    row("Disk in DF1", disk(1), Item::OpenDrive(1)),
                    act("Save state", "", Action::SaveState),
                    act("Load state", state, Action::LoadState),
                    act("Restart the Amiga", "", Action::Restart),
                    row("Settings", "", Item::OpenSettings),
                    row("Keys", "", Item::OpenKeys),
                    act("Quit", "", Action::Quit),
                ]
            }
            Page::Drive(number) => {
                let drive = &self.info.drives[number];
                let mut rows = vec![row("Back", "", Item::Back)];
                if number == 1 && !self.info.second_drive {
                    rows.push(act("Connect without a disk", "", Action::ConnectSecondDrive));
                }
                if let Some(next) = &drive.next {
                    rows.push(act("Next disk", next, Action::NextDisk(number)));
                }
                if self.info.drives[0].status.is_some() {
                    rows.push(act("Save disk of this program", "", Action::SaveDisk(number)));
                }
                if let Some(status) = &drive.status {
                    rows.push(act("Eject", status, Action::Eject(number)));
                }
                rows.push(row("", "", Item::Nothing));
                rows.extend(self.files.iter().cloned());
                rows
            }
            Page::Settings => vec![
                row("Back", "", Item::Back),
                row(
                    "Mouse speed",
                    format!("{:.1}", self.settings.mouse_speed),
                    Item::MouseSpeed,
                ),
                row(
                    "Volume",
                    match self.settings.volume {
                        0 => "off".into(),
                        volume => format!("{} %", volume * 100 / MAX_VOLUME),
                    },
                    Item::Volume,
                ),
            ],
            Page::Keys => std::iter::once(row("Back", "", Item::Back))
                .chain(std::iter::once("").chain(KEYS).map(|text| row(text, "", Item::Nothing)))
                .collect(),
        }
    }

    /// Opens the page of a drive, in the folder of its disk.
    fn open_drive(&mut self, number: usize) {
        let paths = [number, 1 - number].map(|number| self.info.drives[number].path.clone());
        let disk = paths.into_iter().flatten().next();
        let folder = disk.as_deref().and_then(Path::parent).unwrap_or(&self.disks);
        let folder = std::path::absolute(folder).unwrap_or(folder.to_path_buf());
        self.read(Some(folder));
        self.show(Page::Drive(number));
        self.find_entry();
        if let Some(disk) = self.info.drives[number].path.clone() {
            self.find(|row| matches!(&row.item, Item::Do(Action::Insert(_, path)) if name(path) == name(&disk)));
        }
    }

    fn read(&mut self, folder: Option<PathBuf>) {
        let title = folder
            .as_ref()
            .map_or("This computer".into(), |folder| folder.display().to_string());
        self.files = vec![row(title, "", Item::Nothing)];
        let content = match &folder {
            Some(path) => {
                let parent = path.parent().map(Path::to_path_buf);
                if parent.is_some() || cfg!(windows) {
                    self.files.push(row(ABOVE, "folder above", Item::Folder(parent)));
                }
                read_folder(path)
            }
            None => Ok([roots(), Vec::new()]),
        };
        match content {
            Ok([folders, disks]) => {
                let empty = folders.is_empty() && disks.is_empty();
                self.files.extend(
                    folders
                        .into_iter()
                        .map(|path| row(name(&path), "folder", Item::Folder(Some(path)))),
                );
                // The number of the drive is filled in when one is chosen.
                self.files.extend(
                    disks
                        .into_iter()
                        .map(|path| row(name(&path), "", Item::Do(Action::Insert(0, path)))),
                );
                if empty {
                    self.files.push(row("no ADF or DMS files here", "", Item::Nothing));
                }
            }
            Err(error) => self
                .files
                .push(row(format!("cannot read this folder: {error}"), "", Item::Nothing)),
        }
        self.folder = folder;
    }

    /// Opens a folder from the list. The cursor goes to the one left behind, or
    /// to the first entry.
    fn open_folder(&mut self, folder: Option<PathBuf>) {
        let left = self.folder.clone();
        self.read(folder);
        self.top = 0;
        let found = self.find(|row| left.is_some() && row.text != ABOVE && row.item == Item::Folder(left.clone()));
        if !found {
            self.find_entry();
        }
    }

    /// Moves the cursor to the first folder or disk, or to the folder above if
    /// there is none.
    fn find_entry(&mut self) {
        let entry = |row: &Row| matches!(row.item, Item::Folder(_) | Item::Do(Action::Insert(..)));
        if !self.find(|row| entry(row) && row.text != ABOVE) {
            self.find(entry);
        }
    }

    /// Moves the cursor to the first row like this, if there is one, and shows
    /// what is around it.
    fn find(&mut self, wanted: impl Fn(&Row) -> bool) -> bool {
        let rows = self.rows();
        let found = rows.iter().position(wanted);
        if let Some(index) = found {
            self.top = index.saturating_sub(ROWS / 2).min(rows.len().saturating_sub(ROWS));
            self.move_to(index);
        }
        found.is_some()
    }

    /// Moves the cursor to a row, or the nearest one that can be chosen.
    fn move_to(&mut self, index: usize) {
        let rows = self.rows();
        let index = index.min(rows.len() - 1);
        let usable = |index: &usize| rows[*index].item != Item::Nothing;
        let forward = index >= self.cursor;
        let after = (index..rows.len()).find(usable);
        let before = (0..=index).rev().find(usable);
        let target = if forward { after.or(before) } else { before.or(after) };
        let target = target.unwrap_or(0);
        if target != self.cursor {
            self.unsure = None;
        }
        self.cursor = target;
        // Text above the first choice stays in view.
        let first = if (0..rows.len()).find(usable) == Some(target) {
            0
        } else {
            target
        };
        self.top = self.top.min(first).max((target + 1).saturating_sub(ROWS));
    }

    /// Moves to the next row that starts with a letter.
    fn jump(&mut self, letter: char) {
        let rows = self.rows();
        let starts = |row: &Row| {
            let first = row.text.chars().next();
            row.item != Item::Nothing && first.is_some_and(|first| first.to_lowercase().eq(letter.to_lowercase()))
        };
        let mut others = (1..=rows.len()).map(|step| (self.cursor + step) % rows.len());
        if let Some(index) = others.find(|&index| starts(&rows[index])) {
            self.move_to(index);
        }
    }

    pub fn key(&mut self, key: MenuKey) -> Option<Action> {
        let last = self.rows().len() - 1;
        match key {
            MenuKey::Up => self.move_to(self.cursor.saturating_sub(1)),
            MenuKey::Down => self.move_to(self.cursor + 1),
            MenuKey::PageUp => self.move_to(self.cursor.saturating_sub(ROWS - 1)),
            MenuKey::PageDown => self.move_to((self.cursor + ROWS - 1).min(last)),
            MenuKey::Home => self.move_to(0),
            MenuKey::End => self.move_to(last),
            MenuKey::Left => return self.change(false),
            MenuKey::Right => return self.change(true),
            MenuKey::Enter => return self.choose(),
            MenuKey::Back => return self.back(),
            MenuKey::Parent => {
                let parent = self.files.iter().find(|row| row.text == ABOVE).cloned();
                if let (Page::Drive(_), Some(Item::Folder(parent))) = (self.page, parent.map(|row| row.item)) {
                    self.open_folder(parent);
                }
            }
            MenuKey::Letter(letter) => self.jump(letter),
        }
        None
    }

    fn back(&mut self) -> Option<Action> {
        let from = match self.page {
            Page::Main => return Some(Action::Close),
            Page::Drive(number) => Item::OpenDrive(number),
            Page::Settings => Item::OpenSettings,
            Page::Keys => Item::OpenKeys,
        };
        self.show(Page::Main);
        self.find(|row| row.item == from);
        None
    }

    /// Changes the setting under the cursor by one step.
    fn change(&mut self, up: bool) -> Option<Action> {
        let step = if up { 1.0 } else { -1.0 };
        match self.rows()[self.cursor].item {
            Item::MouseSpeed => {
                let tenths = (self.settings.mouse_speed * 10.0).round() + step;
                self.settings.mouse_speed = tenths.clamp(1.0, 50.0) / 10.0;
            }
            Item::Volume => {
                let volume = self.settings.volume as f64 + step;
                self.settings.volume = volume.clamp(0.0, MAX_VOLUME as f64) as u32;
            }
            _ => return None,
        }
        Some(Action::Change(self.settings))
    }

    /// Does what the row under the cursor says.
    fn choose(&mut self) -> Option<Action> {
        let action = match self.rows().swap_remove(self.cursor).item {
            Item::Do(action) => action,
            Item::OpenDrive(number) => {
                self.open_drive(number);
                return None;
            }
            Item::OpenSettings => {
                self.show(Page::Settings);
                return None;
            }
            Item::OpenKeys => {
                self.show(Page::Keys);
                return None;
            }
            Item::Folder(folder) => {
                self.open_folder(folder);
                return None;
            }
            Item::Back => return self.back(),
            Item::Nothing | Item::MouseSpeed | Item::Volume => return None,
        };
        // These lose what the program has done since it was last saved.
        let careful = match action {
            Action::Restart => true,
            Action::LoadState => self.info.has_state,
            _ => false,
        };
        if careful && self.unsure.as_ref() != Some(&action) {
            self.unsure = Some(action);
            return None;
        }
        self.unsure = None;
        let action = match (action, self.page) {
            (Action::Insert(_, path), Page::Drive(number)) => Action::Insert(number, path),
            (action, _) => action,
        };
        if let Page::Drive(_) = self.page {
            self.show(Page::Main);
        }
        Some(action)
    }

    /// The row at a place on the canvas that can be chosen.
    fn row_at(&self, [x, y]: [usize; 2]) -> Option<usize> {
        let inside = (PANEL[0]..PANEL[0] + PANEL_SIZE[0]).contains(&x);
        let line = y.checked_sub(ROWS_Y)? / ROW_HEIGHT;
        let index = self.top + line;
        let rows = self.rows();
        let usable = rows.get(index).is_some_and(|row| row.item != Item::Nothing);
        (inside && line < ROWS && usable).then_some(index)
    }

    /// The mouse has moved to this place.
    pub fn point(&mut self, place: [usize; 2]) {
        if let Some(index) = self.row_at(place) {
            self.move_to(index);
        }
    }

    pub fn click(&mut self, place: [usize; 2]) -> Option<Action> {
        let index = self.row_at(place)?;
        self.move_to(index);
        if matches!(self.rows()[index].item, Item::MouseSpeed | Item::Volume) {
            // The value is between two arrows.
            let end = LEFT + COLUMNS * LETTER[0];
            let start = end - SETTING * LETTER[0];
            return (start..end)
                .contains(&place[0])
                .then(|| self.change(place[0] >= (start + end) / 2))?;
        }
        self.choose()
    }

    /// `notice` is a message from the emulator.
    pub fn draw(&self, canvas: &mut Canvas, notice: Option<&str>) {
        let border = |edge: usize| (PANEL.map(|at| at - edge), PANEL_SIZE.map(|size| size + 2 * edge));
        for (edge, color) in [(4, BLACK), (2, WHITE), (0, BLUE)] {
            let (at, size) = border(edge);
            canvas.fill(at, size, color);
        }
        let title = match self.page {
            Page::Main => "Amiga 500 emulator",
            Page::Drive(0) => "Disk in DF0",
            Page::Drive(_) => "Disk in DF1, the second drive",
            Page::Settings => "Settings",
            Page::Keys => "Keys",
        };
        canvas.fill(PANEL, [PANEL_SIZE[0], LETTER[1] + 16], WHITE);
        canvas.text([LEFT, TITLE_Y - 4], title, BLUE);

        let rows = self.rows();
        for (line, (index, row)) in rows.iter().enumerate().skip(self.top).take(ROWS).enumerate() {
            let y = ROWS_Y + line * ROW_HEIGHT;
            let chosen = index == self.cursor;
            if chosen {
                canvas.fill([PANEL[0], y], [PANEL_SIZE[0], ROW_HEIGHT], ORANGE);
            }
            let color = match &row.item {
                _ if chosen => BLACK,
                Item::Nothing if self.page != Page::Keys => ORANGE,
                _ => WHITE,
            };
            let y = y + (ROW_HEIGHT - LETTER[1]) / 2;
            let value = match row.item {
                Item::MouseSpeed | Item::Volume => format!("<{:^width$}>", row.value, width = SETTING - 2),
                _ => shorten(&row.value, COLUMNS - 28),
            };
            let space = COLUMNS - value.chars().count();
            let text = shorten(&row.text, space - !value.is_empty() as usize);
            canvas.text([LEFT, y], &text, color);
            canvas.text([LEFT + space * LETTER[0], y], &value, color);
        }
        for (more, line) in [(self.top > 0, 0), (self.top + ROWS < rows.len(), ROWS - 1)] {
            if more {
                let y = ROWS_Y + line * ROW_HEIGHT + (ROW_HEIGHT - LETTER[1]) / 2;
                let sign = if line == 0 { "^" } else { "v" };
                canvas.text([LEFT + (COLUMNS + 1) * LETTER[0] - 4, y], sign, WHITE);
            }
        }

        if let Some(notice) = notice {
            canvas.text([LEFT, NOTICE_Y], &shorten(notice, COLUMNS), ORANGE);
        }
        let hint = match self.page {
            Page::Main => "Up, Down and Enter, or the mouse      Esc: back to the Amiga",
            Page::Drive(1) if !self.info.second_drive => {
                "Many programs only notice a new drive when the Amiga is restarted."
            }
            Page::Drive(_) => "A letter: jump to a name    Backspace: folder above    Esc: back",
            Page::Settings => "Left and Right change a setting    Esc: back",
            Page::Keys => "Esc: back",
        };
        canvas.text([LEFT, HINT_Y], hint, WHITE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::picture::{Picture, Place, HEIGHT, WIDTH};
    use MenuKey::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new(test: &str, files: &[&str]) -> Folder {
            let folder = std::env::temp_dir().join(format!("amiga500-menu-{test}-{}", std::process::id()));
            for file in files {
                let path = folder.join(file);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, "").unwrap();
            }
            Folder(folder)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn menu(folder: &Folder) -> Menu {
        let mut menu = Menu::new(folder.0.clone(), Settings::default());
        menu.open();
        menu
    }

    fn press(menu: &mut Menu, keys: &[MenuKey]) -> Option<Action> {
        keys.iter().fold(None, |_, &key| menu.key(key))
    }

    fn chosen(menu: &Menu) -> String {
        menu.rows().swap_remove(menu.cursor).text
    }

    /// The place of a row, as the mouse would point at it.
    fn place(menu: &Menu, text: &str) -> [usize; 2] {
        let index = menu.rows().iter().position(|row| row.text == text).unwrap();
        [LEFT + 20, ROWS_Y + (index - menu.top) * ROW_HEIGHT + 5]
    }

    #[test]
    fn disks_are_chosen_from_folders() {
        let files = [
            "Zool/Zool.adf",
            "Game/Game B.ADF",
            "Game/Game A.adf",
            "Game/Game A.changed.adf",
            "Game/Copy.changed.adf",
            "Game/Packed.dms",
            "Game/Packed.changed.adf",
            "Game/Game A.state",
            "Game/readme.txt",
        ];
        let folder = Folder::new("folders", &files);
        let mut menu = menu(&folder);
        assert_eq!(press(&mut menu, &[Down, Enter, Letter('g')]), None);
        assert_eq!(chosen(&menu), "Game");
        menu.key(Enter);
        let names: Vec<String> = menu.files[2..].iter().map(|row| row.text.clone()).collect();
        assert_eq!(names, ["Copy.changed.adf", "Game A.adf", "Game B.ADF", "Packed.dms"]);
        assert_eq!(chosen(&menu), "Copy.changed.adf");

        // Back up, and in again.
        menu.key(Parent);
        assert_eq!(chosen(&menu), "Game");
        let disk = folder.0.join("Game").join("Game B.ADF");
        let action = press(&mut menu, &[Enter, Letter('G'), Letter('G'), Enter]);
        assert_eq!(action, Some(Action::Insert(0, disk.clone())));
        assert_eq!(chosen(&menu), "Continue");

        // The next time it starts at the disk in the drive; for the other drive
        // in the same folder.
        let mut info = Info::default();
        info.drives[0] = DriveInfo {
            status: Some("Game B.ADF".into()),
            path: Some(disk),
            next: None,
        };
        assert!(menu.set_info(&info) && !menu.set_info(&info));
        press(&mut menu, &[Down, Enter]);
        assert_eq!(chosen(&menu), "Game B.ADF");
        let action = press(&mut menu, &[Back, Down, Enter, Letter('p'), Enter]);
        let packed = folder.0.join("Game").join("Packed.dms");
        assert_eq!(action, Some(Action::Insert(1, packed)));
    }

    #[test]
    fn risky_choices_need_a_second_press() {
        let folder = Folder::new("risky", &[]);
        let mut menu = menu(&folder);
        menu.key(Letter('r'));
        assert_eq!(menu.key(Enter), None);
        assert_eq!(menu.key(Enter), Some(Action::Restart));
        // Moving away forgets the first.
        assert_eq!(press(&mut menu, &[Enter, Up, Down, Enter]), None);
        // Without a state there is nothing to lose: the emulator says so.
        assert_eq!(press(&mut menu, &[Up, Enter]), Some(Action::LoadState));
        let info = Info {
            has_state: true,
            ..Info::default()
        };
        menu.set_info(&info);
        assert_eq!(menu.key(Enter), None);
        assert_eq!(menu.key(Enter), Some(Action::LoadState));
        assert_eq!(menu.key(Back), Some(Action::Close));
    }

    #[test]
    fn settings_have_limits() {
        let folder = Folder::new("settings", &[]);
        let mut menu = menu(&folder);
        assert_eq!(press(&mut menu, &[Letter('s'), Letter('s'), Enter, Down]), None);
        assert_eq!(chosen(&menu), "Mouse speed");
        let change = |mouse_speed, volume| Some(Action::Change(Settings { mouse_speed, volume }));
        assert_eq!(menu.key(Right), change(0.9, 10));
        assert_eq!(press(&mut menu, &[Left; 20]), change(0.1, 10));
        assert_eq!(press(&mut menu, &[Down, Right]), change(0.1, 10));
        assert_eq!(press(&mut menu, &[Left; 12]), change(0.1, 0));
        // The arrows also work with the mouse, and the name does nothing.
        let [name, y] = place(&menu, "Volume");
        let end = LEFT + COLUMNS * LETTER[0];
        assert_eq!(menu.click([end - 2, y]), change(0.1, 1));
        assert_eq!(menu.click([end - SETTING * LETTER[0] + 2, y]), change(0.1, 0));
        assert_eq!(menu.click([name, y]), None);
    }

    #[test]
    fn long_lists_scroll() {
        let names: Vec<String> = (0..50).map(|number| format!("{number:02}.adf")).collect();
        let folder = Folder::new("long", &names.iter().map(String::as_str).collect::<Vec<_>>());
        let mut menu = menu(&folder);
        press(&mut menu, &[Down, Enter]);
        let rows = menu.rows().len();
        for key in [Down, PageDown, Up, PageUp, End, Home] {
            for _ in 0..60 {
                menu.key(key);
                assert!((menu.top..menu.top + ROWS).contains(&menu.cursor));
                assert!(menu.top + ROWS <= rows);
                assert_ne!(menu.rows()[menu.cursor].item, Item::Nothing);
            }
        }
        assert_eq!((menu.top, menu.cursor), (0, 0));
        press(&mut menu, &[End, Up]);
        let place = place(&menu, "47.adf");
        menu.point(place);
        assert_eq!(chosen(&menu), "47.adf");
        let action = menu.click(place);
        assert_eq!(action, Some(Action::Insert(0, folder.0.join("47.adf"))));
        assert_eq!(menu.click([0, 0]), None);
    }

    #[test]
    fn long_names_lose_their_middle() {
        assert_eq!(shorten("Game A.adf", 10), "Game A.adf");
        assert_eq!(shorten("A very long game B.adf", 13), "A ver...B.adf");
    }

    /// Every page fits on the canvas, with names of any length, and the mouse
    /// finds in the window what is drawn there.
    #[test]
    fn pages_are_drawn_where_the_mouse_finds_them() {
        let long = "ä long name ".repeat(12) + "A.adf";
        let folder = Folder::new("drawn", &[&long, "Short.adf"]);
        let mut menu = menu(&folder);
        let mut info = Info::default();
        info.drives[0].status = Some(long.clone());
        info.drives[0].path = Some(folder.0.join(&long));
        info.drives[0].next = Some(long.clone());
        menu.set_info(&info);
        let mut canvas = Canvas::new();
        for page in [Page::Settings, Page::Keys, Page::Main] {
            menu.show(page);
            menu.draw(&mut canvas, Some(&long));
        }
        menu.open_drive(0);
        canvas.dim(&Picture::new());
        menu.draw(&mut canvas, None);
        for (width, height) in [(752, 572), (1600, 900), (500, 900)] {
            let mut window = vec![0; width * height];
            canvas.draw(&mut window, width, height);
            let place = Place::new(width, height);
            let orange = |&i: &usize| window[i] == ORANGE;
            let first = (0..window.len()).find(orange).unwrap();
            let found = place.find((first % width) as f64 + 0.5, (first / width) as f64 + 0.5);
            let [x, y] = found.unwrap();
            assert_eq!(canvas.pixels()[y * WIDTH + x], ORANGE);
            assert!(y < HEIGHT);
            assert_eq!(place.find(-1.0, 5.0), None);
        }
    }
}
