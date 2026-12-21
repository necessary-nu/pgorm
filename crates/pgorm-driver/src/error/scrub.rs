use std::error;
use std::fmt;

use super::{DbError, Error};

#[derive(Debug)]
pub(super) struct ScrubbedCause(pub(super) String);

impl fmt::Display for ScrubbedCause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl error::Error for ScrubbedCause {}

impl DbError {
    /// Clone this error with scrubbed `message`, `detail`, `hint` and `where`
    /// fields, keeping every structural diagnostic field (`code`, `severity`,
    /// `schema`, `table`, `column`, `datatype`, `constraint`, etc.) intact.
    #[doc(hidden)]
    pub fn with_scrubbed_fields(
        &self,
        message: String,
        detail: Option<String>,
        hint: Option<String>,
        where_: Option<String>,
    ) -> Self {
        let mut scrubbed = self.clone();
        scrubbed.message = message;
        scrubbed.detail = detail;
        scrubbed.hint = hint;
        scrubbed.where_ = where_;
        scrubbed
    }
}

impl Error {
    /// Returns the scrubbed [`DbError`] when redacted or masked values were
    /// scrubbed from this error, or the original [`DbError`] otherwise.
    ///
    /// [`as_db_error`](Self::as_db_error) remains the explicit route to the
    /// raw server error.
    pub fn scrubbed_db_error(&self) -> Option<&DbError> {
        self.0.scrubbed_db.as_ref().or_else(|| self.as_db_error())
    }

    /// Attach a scrubbed [`DbError`] view used by `Debug`, `Error::source` and
    /// [`scrubbed_db_error`](Self::scrubbed_db_error), leaving
    /// [`as_db_error`](Self::as_db_error) untouched as the explicit raw route.
    #[doc(hidden)]
    pub fn with_scrubbed_db(mut self, db: DbError) -> Self {
        self.0.scrubbed_db = Some(db);
        self
    }

    /// Attach a scrubbed cause description used by `Debug` and `Error::source`
    /// for non-`DbError` driver errors.
    #[doc(hidden)]
    pub fn with_scrubbed_cause(mut self, cause: String) -> Self {
        self.0.scrubbed_cause = Some(ScrubbedCause(cause));
        self
    }
}
