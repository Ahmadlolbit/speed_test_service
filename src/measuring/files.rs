use std::sync::Arc;

use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::get;
use serde::Serialize;

use crate::answer;

const MEBIBYTE: u64 = 1_048_576;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TestFile {
    pub name: String,
    pub size: u64,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestFiles(Arc<[TestFile]>);

#[derive(Serialize)]
struct Listing<'a> {
    files: &'a [TestFile],
}

impl TestFiles {
    pub fn from_sizes_mb(sizes_mb: &[u64]) -> TestFiles {
        TestFiles(
            sizes_mb
                .iter()
                .map(|size| TestFile {
                    name: format!("test-{size}MB.bin"),
                    size: size.saturating_mul(MEBIBYTE),
                    label: format!("{size} MB"),
                })
                .collect(),
        )
    }

    pub fn all(&self) -> &[TestFile] {
        &self.0
    }

    pub fn find(&self, name: &str) -> Option<&TestFile> {
        self.0.iter().find(|file| file.name == name)
    }
}

pub fn routes(files: TestFiles) -> Router {
    Router::new()
        .route("/api/files", get(list))
        .with_state(files)
}

async fn list(State(files): State<TestFiles>) -> Response {
    answer::json(StatusCode::OK, &Listing { files: files.all() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_of_n_mb_has_its_name_size_and_label() {
        let files = TestFiles::from_sizes_mb(&[1, 1024]);
        assert_eq!(
            files.all(),
            [
                TestFile {
                    name: "test-1MB.bin".into(),
                    size: 1_048_576,
                    label: "1 MB".into(),
                },
                TestFile {
                    name: "test-1024MB.bin".into(),
                    size: 1_073_741_824,
                    label: "1024 MB".into(),
                },
            ]
        );
    }

    #[test]
    fn a_file_is_found_by_its_exact_name() {
        let files = TestFiles::from_sizes_mb(&[5, 10]);
        assert_eq!(
            files.find("test-10MB.bin").map(|file| file.size),
            Some(10_485_760)
        );
        assert_eq!(files.find("test-2MB.bin"), None);
        assert_eq!(files.find("TEST-5MB.BIN"), None);
    }

    #[test]
    fn the_listing_is_the_json_go_writes() {
        let files = TestFiles::from_sizes_mb(&[1]);
        let listing = serde_json::to_string(&Listing { files: files.all() }).unwrap();
        assert_eq!(
            listing,
            r#"{"files":[{"name":"test-1MB.bin","size":1048576,"label":"1 MB"}]}"#
        );
    }
}
