//! Fixtures for records saved before standalone side chats were retired.
use super::{Service, json};

impl Service {
    pub async fn family_fork(&self, parent: &str, legacy_side: bool) -> String {
        let url = format!("/api/threads/{parent}/fork");
        let (status, thread) = self.send(&url, json!({})).await;
        assert_eq!(status, 201, "{thread}");
        assert_eq!(thread["lifecycle"]["parent_thread_id"], parent);
        let id = thread["id"].as_str().unwrap().to_owned();
        if legacy_side {
            self.mark_legacy_side(&id);
        }
        id
    }

    pub fn mark_legacy_side(&self, id: &str) {
        let db = rusqlite::Connection::open(self.data.join("orbyn.sqlite3")).unwrap();
        assert_eq!(
            db.execute(
                "UPDATE threads SET relation = 'side' WHERE id = ?1 AND relation = 'fork'",
                [id]
            )
            .unwrap(),
            1
        );
    }
}
