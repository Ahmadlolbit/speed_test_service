use cucumber::gherkin::Step;
use cucumber::then;
use serde_json::Value;

use crate::world::{Outcome, Service};

#[then(regex = r"^the files are:$")]
fn the_files_are(service: &mut Service, #[step] step: &Step) -> Outcome {
    let body = &service.answer()?.body;
    let text = String::from_utf8_lossy(body);
    let listing: Value = serde_json::from_slice(body)
        .map_err(|error| format!("the answer is not a list of files: {error}: {text}"))?;
    let files = listing["files"]
        .as_array()
        .ok_or_else(|| format!("the answer is not a list of files: {text}"))?;

    let mut got = Vec::new();
    for (index, file) in files.iter().enumerate() {
        let position = index + 1;
        let name = file["name"]
            .as_str()
            .ok_or_else(|| format!("the name of file {position} is not text: {text}"))?;
        let size = file["size"]
            .as_u64()
            .ok_or_else(|| format!("the size of file {position} is not a whole number: {text}"))?;
        let label = file["label"]
            .as_str()
            .ok_or_else(|| format!("the label of file {position} is not text: {text}"))?;
        got.push(format!("{name} {size} {label}"));
    }

    let table = step
        .table
        .as_ref()
        .ok_or_else(|| "the step has no table".to_string())?;
    let want: Vec<String> = table
        .rows
        .iter()
        .skip(1)
        .map(|row| format!("{} {} {}", row[0], row[1], row[2]))
        .collect();
    if got.len() != want.len() {
        return Err(format!(
            "the answer lists {} files, want {}: {text}",
            got.len(),
            want.len()
        ));
    }
    for (index, (got, want)) in got.iter().zip(&want).enumerate() {
        if got != want {
            return Err(format!("file {} is {got:?}, want {want:?}", index + 1));
        }
    }
    Ok(())
}
