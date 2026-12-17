use serde::{Deserialize, Serialize};

use crate::containers::{clean_metadata, CleanResult, ContainerError};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplaceMode { VerifyAndReplace, SeparateCopy }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransactionState {
    Inspected, Staged, Verified, AwaitingAndroidApproval, Committed, RolledBack, Rejected,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CleanOptions {
    pub remove_content_credentials: bool,
    pub mode: ReplaceMode,
    pub delete_original_after_copy: bool,
}

impl Default for CleanOptions {
    fn default() -> Self {
        Self {
            remove_content_credentials: false,
            mode: ReplaceMode::VerifyAndReplace,
            delete_original_after_copy: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CleanReceipt {
    pub source_sha256: String,
    pub cleaned_sha256: String,
    pub source_bytes: u64,
    pub cleaned_bytes: u64,
    pub removed_segments: usize,
    pub remove_content_credentials: bool,
    pub state: TransactionState,
    pub created_epoch_seconds: i64,
}

pub fn stage_bytes(input: &[u8], options: &CleanOptions) -> Result<(Vec<u8>, CleanResult), CleanError> {
    if input.is_empty() { return Err(CleanError::EmptyInput); }
    let (output, result) = clean_metadata(input, options.remove_content_credentials)?;
    if output.is_empty() || output.len() > input.len() { return Err(CleanError::UnsafeOutput); }
    Ok((output, result))
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CleanError {
    #[error(transparent)]
    Container(#[from] ContainerError),
    #[error("source file is empty")]
    EmptyInput,
    #[error("cleaned output failed safety invariants")]
    UnsafeOutput,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provenance_removal_and_source_deletion_are_opt_in() {
        let options = CleanOptions::default();
        assert!(!options.remove_content_credentials);
        assert!(!options.delete_original_after_copy);
        assert_eq!(options.mode, ReplaceMode::VerifyAndReplace);
    }
}
