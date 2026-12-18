//! Mapping between native tray menu item ids and UI commands.

/// Menu item id for "show the main window".
pub const MENU_ID_SHOW: &str = "show";
/// Menu item id for "quit the application and stop the sidecar".
pub const MENU_ID_QUIT: &str = "quit";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayCommand {
    Show,
    Quit,
}

/// Translate a tray menu item id into a command; unknown ids are ignored.
pub fn parse_menu_id(id: &str) -> Option<TrayCommand> {
    match id {
        MENU_ID_SHOW => Some(TrayCommand::Show),
        MENU_ID_QUIT => Some(TrayCommand::Quit),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_known_menu_ids() {
        assert_eq!(parse_menu_id(MENU_ID_SHOW), Some(TrayCommand::Show));
        assert_eq!(parse_menu_id(MENU_ID_QUIT), Some(TrayCommand::Quit));
    }

    #[test]
    fn ignores_unknown_menu_ids() {
        assert_eq!(parse_menu_id("about"), None);
        assert_eq!(parse_menu_id(""), None);
        assert_eq!(parse_menu_id("SHOW"), None);
    }
}