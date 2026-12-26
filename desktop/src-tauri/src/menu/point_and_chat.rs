//! The macOS File item follows the feature setting independently of shortcut conflicts.
use tauri::{AppHandle, Manager, menu::MenuItem};

pub(super) const ID: &str = "point-and-chat";

struct PointAndChatItem(MenuItem<tauri::Wry>);

pub(super) fn register(app: &AppHandle, item: &MenuItem<tauri::Wry>) {
    app.manage(PointAndChatItem(item.clone()));
    sync_point_and_chat(app);
}

pub(crate) fn sync_point_and_chat(app: &AppHandle) {
    if let Some(item) = app.try_state::<PointAndChatItem>() {
        let _ = item
            .0
            .set_enabled(app.state::<crate::snapshot::SnapShot>().enabled());
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Os, file_entries, item_at};
    use super::ID;

    #[test]
    fn only_the_mac_file_menu_offers_point_and_chat_without_an_accelerator() {
        let item = item_at(ID, "Point and Chat", None);
        assert_eq!(file_entries(Os::Mac).get(1), Some(&item));
        assert!(!file_entries(Os::Other).contains(&item));
    }
}
