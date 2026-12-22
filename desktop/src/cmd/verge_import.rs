use super::{CmdResult, StringifyErr as _};
use crate::feat::{self, ClashVergeImportOptions, ClashVergeImportReport, ClashVergeSummary};

pub async fn detect_clash_verge_source() -> Option<ClashVergeSummary> {
    feat::detect_clash_verge_source().await
}

pub fn clash_verge_source_found() -> bool {
    feat::clash_verge_source_found()
}

pub async fn check_clash_verge_import_prompt() -> CmdResult<Option<ClashVergeSummary>> {
    feat::check_first_run_verge_import().await.stringify_err()
}

pub async fn dismiss_clash_verge_import() -> CmdResult<()> {
    feat::write_clash_verge_import_marker().await.stringify_err()
}

pub async fn import_from_clash_verge(options: ClashVergeImportOptions) -> CmdResult<ClashVergeImportReport> {
    feat::import_from_clash_verge(options)
        .await
        .map_err(|error| super::proxy_aware_error(&error))
}
