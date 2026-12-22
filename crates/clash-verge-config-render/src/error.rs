#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ImportError {
    #[error("expected a valid {0} section")]
    InvalidSection(&'static str),
    #[error("a node name is empty, reserved or already in use")]
    NameConflict,
    #[error("the selected profile has no routing rules")]
    NoRules,
    #[error("a profile needs nodes or a proxy provider to use these rules")]
    NoNodes,
}
