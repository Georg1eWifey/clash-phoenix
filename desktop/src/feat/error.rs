//! How an operation tells the interface what went wrong.

use crate::core::proxy_control::SysproxyFailure;
use std::fmt;

pub type FeatResult<T = ()> = Result<T, Failure>;

/// A failure whose `detail` is complete on its own, unlike the outermost message of an error chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    /// Names what failed when the interface has its own words for it.
    pub code: Option<&'static str>,
    pub detail: String,
}

impl Failure {
    pub fn coded(code: &'static str, detail: impl fmt::Display) -> Self {
        Self {
            code: Some(code),
            detail: detail.to_string(),
        }
    }
}

impl From<anyhow::Error> for Failure {
    fn from(error: anyhow::Error) -> Self {
        Self {
            code: SysproxyFailure::from_chain(&error).map(SysproxyFailure::code),
            detail: format!("{error:#}"),
        }
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.detail)
    }
}

impl std::error::Error for Failure {}

pub(super) trait WithCode<T> {
    fn with_code(self, code: &'static str) -> FeatResult<T>;
}

impl<T, E: fmt::Display> WithCode<T> for Result<T, E> {
    fn with_code(self, code: &'static str) -> FeatResult<T> {
        // Alternate formatting expands the full `anyhow` context chain.
        self.map_err(|error| Failure::coded(code, format_args!("{error:#}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Context as _;

    #[test]
    fn coded_failures_preserve_the_context_chain() {
        let source: anyhow::Result<()> = Err(anyhow::anyhow!("connection refused"))
            .context("failed to reach the mihomo core")
            .context("failed to restart the core");

        assert_eq!(
            source.with_code("PROFILE_SWITCH_FAILED"),
            Err(Failure {
                code: Some("PROFILE_SWITCH_FAILED"),
                detail: "failed to restart the core: failed to reach the mihomo core: connection refused".into(),
            })
        );
    }

    #[test]
    fn a_system_proxy_failure_is_classified_wherever_it_is_in_the_chain() {
        let error = anyhow::Error::new(sysproxy::Error::RequiresAdminPrivileges)
            .context(SysproxyFailure::PrivilegeRequired)
            .context("failed to restart the core");

        let failure = Failure::from(error);

        assert_eq!(failure.code, Some("SYSPROXY_PRIVILEGE_REQUIRED"));
        assert!(failure.detail.starts_with("failed to restart the core: "), "{failure}");
        assert_eq!(Failure::from(anyhow::anyhow!("disk full")).code, None);
    }
}
