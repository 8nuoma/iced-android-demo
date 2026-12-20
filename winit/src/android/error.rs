//! Shared error type for the Android platform bridges: `Rejected` names the
//! failed operation and JNI error kind; the throwable goes to logcat.

use std::fmt;

/// Reasons an Android platform request could not be performed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlatformError {
    /// The activity is not stored yet; a later retry may succeed.
    NotRunning,
    /// The platform refused; the message names the operation and JNI kind.
    Rejected(String),
}

impl fmt::Display for PlatformError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotRunning => {
                formatter.write_str("the Android activity is not available")
            }
            Self::Rejected(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for PlatformError {}

#[cfg(test)]
mod tests {
    use super::PlatformError;

    #[test]
    fn not_running_keeps_the_shared_message() {
        assert_eq!(
            PlatformError::NotRunning.to_string(),
            "the Android activity is not available"
        );
    }

    #[test]
    fn rejected_renders_the_operation_and_jni_error_kind() {
        assert_eq!(
            PlatformError::Rejected(String::from(
                "PlatformBridge.notify failed: Java exception was thrown"
            ))
            .to_string(),
            "PlatformBridge.notify failed: Java exception was thrown"
        );
    }
}
