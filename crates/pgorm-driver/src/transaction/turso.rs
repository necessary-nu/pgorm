use crate::Client;

// [spec:pgorm:sem:turso.cleanup]
pub(super) struct SavepointGuard<'a> {
    pub(super) client: &'a Client,
    pub(super) name: &'a str,
    pub(super) complete: bool,
}

impl Drop for SavepointGuard<'_> {
    fn drop(&mut self) {
        if !self.complete {
            self.client.__private_api_rollback(Some(self.name));
        }
    }
}
