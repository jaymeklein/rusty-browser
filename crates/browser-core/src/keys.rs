//! Browser keyboard shortcuts, the same whether focus is in the native window or in a page.

use crate::browser::Action;
use crate::internal::Page;

/// Windows virtual-key codes used by the shortcuts.
pub mod vk {
    pub const TAB: u16 = 0x09;
    pub const LEFT: u16 = 0x25;
    pub const RIGHT: u16 = 0x27;
    pub const F5: u16 = 0x74;
    pub const F6: u16 = 0x75;
    pub const D: u16 = 0x44;
    pub const H: u16 = 0x48;
    pub const O: u16 = 0x4F;
    pub const L: u16 = 0x4C;
    pub const R: u16 = 0x52;
    pub const T: u16 = 0x54;
    pub const W: u16 = 0x57;
    pub const DIGIT_1: u16 = 0x31;
    pub const DIGIT_8: u16 = 0x38;
    pub const DIGIT_9: u16 = 0x39;
}

/// A key press with its modifier state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Key {
    pub vk: u16,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

/// The browser action bound to `key`, if any.
pub fn shortcut(key: Key) -> Option<Action> {
    let Key {
        vk,
        ctrl,
        shift,
        alt,
    } = key;
    match (ctrl, alt) {
        (true, false) => match vk {
            vk::T if !shift => Some(Action::NewTab),
            vk::W if !shift => Some(Action::CloseActive),
            vk::TAB => Some(if shift {
                Action::PrevTab
            } else {
                Action::NextTab
            }),
            vk::DIGIT_1..=vk::DIGIT_8 if !shift => {
                Some(Action::SelectAt(usize::from(vk - vk::DIGIT_1)))
            }
            vk::DIGIT_9 if !shift => Some(Action::SelectLast),
            vk::R if !shift => Some(Action::Reload),
            vk::L if !shift => Some(Action::FocusAddress),
            vk::H if !shift => Some(Action::OpenPage(Page::History)),
            vk::D if !shift => Some(Action::ToggleBookmark),
            vk::O if shift => Some(Action::OpenPage(Page::Bookmarks)),
            _ => None,
        },
        (false, true) if !shift => match vk {
            vk::LEFT => Some(Action::Back),
            vk::RIGHT => Some(Action::Forward),
            vk::D => Some(Action::FocusAddress),
            _ => None,
        },
        (false, false) if !shift => match vk {
            vk::F5 => Some(Action::Reload),
            vk::F6 => Some(Action::FocusAddress),
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctrl(vk: u16) -> Key {
        Key {
            vk,
            ctrl: true,
            ..Key::default()
        }
    }
    fn alt(vk: u16) -> Key {
        Key {
            vk,
            alt: true,
            ..Key::default()
        }
    }
    fn plain(vk: u16) -> Key {
        Key {
            vk,
            ..Key::default()
        }
    }

    #[test]
    fn tab_02_ctrl_t_opens_a_new_tab() {
        assert_eq!(shortcut(ctrl(vk::T)), Some(Action::NewTab));
    }

    #[test]
    fn tab_03_ctrl_w_closes_the_active_tab() {
        assert_eq!(shortcut(ctrl(vk::W)), Some(Action::CloseActive));
    }

    #[test]
    fn tab_05_tab_selection_shortcuts() {
        assert_eq!(shortcut(ctrl(vk::TAB)), Some(Action::NextTab));
        assert_eq!(
            shortcut(Key {
                shift: true,
                ..ctrl(vk::TAB)
            }),
            Some(Action::PrevTab)
        );
        assert_eq!(shortcut(ctrl(vk::DIGIT_1)), Some(Action::SelectAt(0)));
        assert_eq!(shortcut(ctrl(vk::DIGIT_8)), Some(Action::SelectAt(7)));
        assert_eq!(shortcut(ctrl(vk::DIGIT_9)), Some(Action::SelectLast));
    }

    #[test]
    fn nav_06_back_forward_and_reload_shortcuts() {
        assert_eq!(shortcut(alt(vk::LEFT)), Some(Action::Back));
        assert_eq!(shortcut(alt(vk::RIGHT)), Some(Action::Forward));
        assert_eq!(shortcut(plain(vk::F5)), Some(Action::Reload));
        assert_eq!(shortcut(ctrl(vk::R)), Some(Action::Reload));
    }

    #[test]
    fn nav_08_address_bar_focus_shortcuts() {
        assert_eq!(shortcut(ctrl(vk::L)), Some(Action::FocusAddress));
        assert_eq!(shortcut(plain(vk::F6)), Some(Action::FocusAddress));
        assert_eq!(shortcut(alt(vk::D)), Some(Action::FocusAddress));
    }

    #[test]
    fn hist_04_ctrl_h_opens_the_history_page() {
        assert_eq!(shortcut(ctrl(vk::H)), Some(Action::OpenPage(Page::History)));
    }

    #[test]
    fn book_01_ctrl_d_toggles_the_bookmark() {
        assert_eq!(shortcut(ctrl(vk::D)), Some(Action::ToggleBookmark));
    }

    #[test]
    fn book_04_ctrl_shift_o_opens_the_bookmarks_page() {
        let key = Key {
            shift: true,
            ..ctrl(vk::O)
        };
        assert_eq!(shortcut(key), Some(Action::OpenPage(Page::Bookmarks)));
        assert_eq!(shortcut(ctrl(vk::O)), None);
    }

    #[test]
    fn nav_08_unbound_keys_and_modifier_mixes_do_nothing() {
        assert_eq!(shortcut(plain(vk::T)), None);
        assert_eq!(shortcut(plain(vk::LEFT)), None);
        assert_eq!(
            shortcut(Key {
                vk: vk::T,
                ctrl: true,
                alt: true,
                ..Key::default()
            }),
            None
        );
        assert_eq!(
            shortcut(Key {
                vk: vk::F5,
                shift: true,
                ..Key::default()
            }),
            None
        );
    }
}
