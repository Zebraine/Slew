//! Optimistic checks against a session's live state and cached source baseline.
//! Publication additionally verifies the filesystem in save.rs.
use super::{Session, save};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Guard {
    pub revision: Option<u64>,
    pub source_sha256: Option<String>,
    pub destination_sha256: Option<String>,
}

pub(super) fn conflict(field: &str, expected: impl Serialize, actual: impl Serialize) -> Error {
    let mut error = Error::new(
        "conflict",
        format!("Project {field} differs from the expected value."),
    );
    error.details = json!({"field":field, "expected":expected, "actual":actual});
    error
}

impl Session {
    pub(super) fn check_guard(&self, guard: &Guard, allow_destination: bool) -> Result<()> {
        if self.partial {
            let mut error = Error::new(
                "partial_project",
                "This import reported omissions. Patching and saving are disabled.",
            );
            error.details["warnings"] = json!(self.warnings);
            return Err(error);
        }
        self.check_baseline(guard, allow_destination)
    }

    // Restoring an in-memory snapshot can also preserve a partial import.
    pub(super) fn check_baseline(&self, guard: &Guard, allow_destination: bool) -> Result<()> {
        if let Some(hash) = &guard.destination_sha256 {
            if !allow_destination {
                return Err(Error::invalid(
                    "destination_sha256 requires first publication or conversion.",
                ));
            }
            save::validate_hash(hash)?;
        }
        if let Some(hash) = &guard.source_sha256 {
            save::validate_hash(hash)?;
            if !self
                .sha256
                .as_ref()
                .is_some_and(|sha| sha.eq_ignore_ascii_case(hash))
            {
                return Err(conflict("source_sha256", hash, &self.sha256));
            }
        }
        if let Some(revision) = guard.revision
            && revision != self.revision
        {
            return Err(conflict("revision", revision, self.revision));
        }
        Ok(())
    }

    pub(super) fn metadata(&self, reply: &mut Value) {
        reply["revision"] = self.revision.into();
        reply["dirty"] = self.dirty.into();
        reply["has_baseline"] = self.sha256.is_some().into();
        if let Some(hash) = &self.sha256 {
            reply["source_sha256"] = json!(hash);
        }
    }
}
