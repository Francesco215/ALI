//! Keyboard-independent ZMK logic: keymap parsing and editing, physical
//! layouts, and the keycode catalogue. No UI code lives here.

pub mod behaviors;
pub mod catalog;
pub mod keycodes;
pub mod keymap;
pub mod layout;
mod search;
