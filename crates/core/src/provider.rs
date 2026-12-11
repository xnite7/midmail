use crate::model::Message;

/// What one sync tick produced.
pub struct SyncResult {
    pub upserts: Vec<Message>,
    /// remote ids that left the inbox / were deleted
    pub removed: Vec<String>,
    pub new_state: String,
}
