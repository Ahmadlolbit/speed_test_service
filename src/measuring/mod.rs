pub mod download;
pub mod files;
pub mod upload;

use axum::Router;

use crate::app::Context;

use self::download::Block;
use self::files::TestFiles;

pub fn routes(context: &Context) -> Router {
    let files = TestFiles::from_sizes_mb(&context.config.download_file_sizes_mb);
    Router::new()
        .merge(files::routes(files.clone()))
        .merge(download::routes(files, Block::random()))
        .merge(upload::routes(context.config.upload_max_bytes))
}
