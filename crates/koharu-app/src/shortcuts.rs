//! The editor's keyboard-shortcut configuration, persisted as the
//! `[shortcuts]` section of `~/.koharufork/config.toml`.
//!
//! Single-key actions carry their key plus an enabled flag; combinations are
//! described either by a modifier (Ctrl/Alt/Shift) acting on a fixed key, or
//! by a bare toggle for fixed triggers (Delete, Escape, Space). Defaults
//! mirror the historically hardcoded bindings, so an untouched
//! configuration behaves exactly like the release this shipped in.

use koharu_config::Config;
use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum ShortcutModifier {
    #[default]
    Ctrl,
    Alt,
    Shift,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize, Type)]
#[serde(default)]
pub struct ModifierShortcut {
    pub modifier: ShortcutModifier,
    pub enabled: bool,
}

impl Default for ModifierShortcut {
    fn default() -> Self {
        Self {
            modifier: ShortcutModifier::Ctrl,
            enabled: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, Type)]
#[serde(default)]
pub struct ToggleShortcut {
    pub enabled: bool,
}

impl Default for ToggleShortcut {
    fn default() -> Self {
        Self { enabled: true }
    }
}

/// The single-key bindings; every field is one lowercase key.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, Type)]
#[serde(default)]
pub struct KeyBindings {
    pub select: String,
    pub text: String,
    pub ocr_brush: String,
    pub draw: String,
    pub eraser: String,
    pub color_picker: String,
    pub remove: String,
    pub texture_brush: String,
    pub clone_brush: String,
    pub pan: String,
    pub fit: String,
    pub toggle_text: String,
    pub toggle_cleanup: String,
}

impl Default for KeyBindings {
    fn default() -> Self {
        Self {
            select: "v".to_owned(),
            text: "t".to_owned(),
            ocr_brush: "o".to_owned(),
            draw: "b".to_owned(),
            eraser: "e".to_owned(),
            color_picker: "i".to_owned(),
            remove: "j".to_owned(),
            texture_brush: "y".to_owned(),
            clone_brush: "s".to_owned(),
            pan: "h".to_owned(),
            fit: "0".to_owned(),
            toggle_text: "q".to_owned(),
            toggle_cleanup: "w".to_owned(),
        }
    }
}

/// Per-action enabled flags mirroring [`KeyBindings`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, Type)]
#[serde(default)]
pub struct EnabledBindings {
    pub select: bool,
    pub text: bool,
    pub ocr_brush: bool,
    pub draw: bool,
    pub eraser: bool,
    pub color_picker: bool,
    pub remove: bool,
    pub texture_brush: bool,
    pub clone_brush: bool,
    pub pan: bool,
    pub fit: bool,
    pub toggle_text: bool,
    pub toggle_cleanup: bool,
}

impl Default for EnabledBindings {
    fn default() -> Self {
        Self {
            select: true,
            text: true,
            ocr_brush: true,
            draw: true,
            eraser: true,
            color_picker: true,
            remove: true,
            texture_brush: true,
            clone_brush: true,
            pan: true,
            fit: true,
            toggle_text: true,
            toggle_cleanup: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, Type)]
#[serde(default)]
pub struct ShortcutsConfig {
    pub keys: KeyBindings,
    pub enabled: EnabledBindings,
    pub undo: ModifierShortcut,
    pub redo: ModifierShortcut,
    pub select_all: ModifierShortcut,
    pub brush_wheel: ModifierShortcut,
    pub pan_horizontal_wheel: ModifierShortcut,
    pub zoom_wheel: ModifierShortcut,
    pub delete_layers: ToggleShortcut,
    pub cancel_gesture: ToggleShortcut,
    pub space_pan: ToggleShortcut,
}

impl Default for ShortcutsConfig {
    fn default() -> Self {
        Self {
            keys: KeyBindings::default(),
            enabled: EnabledBindings::default(),
            undo: ModifierShortcut {
                modifier: ShortcutModifier::Ctrl,
                enabled: true,
            },
            redo: ModifierShortcut {
                modifier: ShortcutModifier::Ctrl,
                enabled: true,
            },
            select_all: ModifierShortcut {
                modifier: ShortcutModifier::Ctrl,
                enabled: true,
            },
            brush_wheel: ModifierShortcut {
                modifier: ShortcutModifier::Shift,
                enabled: true,
            },
            pan_horizontal_wheel: ModifierShortcut {
                modifier: ShortcutModifier::Alt,
                enabled: true,
            },
            zoom_wheel: ModifierShortcut {
                modifier: ShortcutModifier::Ctrl,
                enabled: true,
            },
            delete_layers: ToggleShortcut::default(),
            cancel_gesture: ToggleShortcut::default(),
            space_pan: ToggleShortcut::default(),
        }
    }
}

impl ShortcutsConfig {
    pub fn load() -> anyhow::Result<Config<Self>> {
        koharu_config::load("shortcuts")
    }
}
