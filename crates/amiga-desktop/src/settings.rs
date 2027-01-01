//! What the menu remembers until the next start, in a small text file.

use std::path::{Path, PathBuf};

pub const MOUSE_SPEEDS: std::ops::RangeInclusive<f64> = 0.05..=20.0;
pub const MAX_VOLUME: u32 = 10;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub mouse_speed: f64,
    /// From 0 to `MAX_VOLUME`.
    pub volume: u32,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            mouse_speed: 0.8,
            volume: MAX_VOLUME,
        }
    }
}

/// The usual folder for settings, so that a new version finds them too.
pub fn settings_path() -> Option<PathBuf> {
    let folder = |name: &str| {
        std::env::var_os(name)
            .filter(|folder| !folder.is_empty())
            .map(PathBuf::from)
    };
    let base = if cfg!(windows) {
        folder("APPDATA")
    } else {
        folder("XDG_CONFIG_HOME").or_else(|| Some(folder("HOME")?.join(".config")))
    };
    Some(base?.join("amiga500").join("settings.txt"))
}

impl Settings {
    /// Anything that is missing or makes no sense gets its normal value.
    pub fn load(path: &Path) -> Settings {
        let mut settings = Settings::default();
        let text = std::fs::read_to_string(path).unwrap_or_default();
        for (name, value) in text.lines().filter_map(|line| line.split_once('=')) {
            let value = value.trim();
            match name.trim() {
                "mouse-speed" => {
                    let speed = value.parse().ok().filter(|speed| MOUSE_SPEEDS.contains(speed));
                    settings.mouse_speed = speed.unwrap_or(settings.mouse_speed);
                }
                "volume" => {
                    let volume = value.parse().ok().filter(|&volume| volume <= MAX_VOLUME);
                    settings.volume = volume.unwrap_or(settings.volume);
                }
                _ => {}
            }
        }
        settings
    }

    /// The volume from 0 to 1.
    pub fn loudness(&self) -> f32 {
        self.volume as f32 / MAX_VOLUME as f32
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let text = format!("mouse-speed = {}\nvolume = {}\n", self.mouse_speed, self.volume);
        let folder = path.parent().unwrap_or(Path::new("."));
        std::fs::create_dir_all(folder)
            .and_then(|()| std::fs::write(path, text))
            .map_err(|error| format!("cannot save {}: {error}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_come_back() {
        let folder = std::env::temp_dir().join(format!("amiga500-settings-{}", std::process::id()));
        let path = folder.join("new").join("settings.txt");
        assert_eq!(Settings::load(&path), Settings::default());
        let changed = Settings {
            mouse_speed: 1.3,
            volume: 4,
        };
        changed.save(&path).unwrap();
        assert_eq!(Settings::load(&path), changed);
        std::fs::write(&path, "volume = 11\nmouse-speed = fast\nsomething\nnew = 1\n").unwrap();
        assert_eq!(Settings::load(&path), Settings::default());
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
