pub mod download;
pub mod files;
pub mod stall;
pub mod transfer;
pub mod upload;

use axum::Router;

use crate::app::Context;

use self::download::Block;
use self::files::TestFiles;
use self::transfer::Transfers;

pub fn routes(context: &Context) -> Router {
    let files = TestFiles::from_sizes_mb(&context.config.download_file_sizes_mb);
    let transfers = Transfers::new(context.config.max_transfers, context.metrics.clone());
    Router::new()
        .merge(files::routes(files.clone()))
        .merge(download::routes(
            files,
            Block::random(),
            context.config.stall_timeout,
            transfers.clone(),
        ))
        .merge(upload::routes(
            context.config.upload_max_bytes,
            context.config.stall_timeout,
            transfers,
        ))
}
