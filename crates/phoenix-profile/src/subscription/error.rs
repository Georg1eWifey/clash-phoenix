#[derive(Debug, thiserror::Error)]
pub enum SubscriptionError {
    #[error("the remote profile data is invalid yaml")]
    InvalidYaml(#[source] serde_yaml_ng::Error),
    #[error("profile does not contain `proxies` or `proxy-providers`")]
    MissingProviders,
}

#[derive(Debug, thiserror::Error)]
#[error("each non-empty line must be a supported node link")]
pub struct InvalidShareLinks {
    /// The first line that is not, counted from 1.
    pub line: Option<usize>,
}
