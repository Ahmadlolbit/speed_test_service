use serde_json::{Map, Value};

pub const MAX_BODY_BYTES: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Report {
    pub ping_ms: f64,
    pub download_mbps: f64,
    pub upload_mbps: f64,
}

impl Report {
    pub fn parse(body: &[u8]) -> Result<Report, String> {
        let Ok(Value::Object(fields)) = serde_json::from_slice::<Value>(body) else {
            return Err("The body is not a JSON object.".to_string());
        };
        Ok(Report {
            ping_ms: number(&fields, "ping_ms", 60_000)?,
            download_mbps: number(&fields, "download_mbps", 100_000)?,
            upload_mbps: number(&fields, "upload_mbps", 100_000)?,
        })
    }
}

fn number(fields: &Map<String, Value>, key: &str, max: u32) -> Result<f64, String> {
    let value = fields
        .get(key)
        .ok_or_else(|| format!("{key} is missing."))?;
    let number = value
        .as_f64()
        .ok_or_else(|| format!("{key} must be a number."))?;
    if (0.0..=f64::from(max)).contains(&number) {
        Ok(number)
    } else {
        Err(format!("{key} must be from 0 to {max}."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(body: &str) -> Result<Report, String> {
        Report::parse(body.as_bytes())
    }

    #[test]
    fn a_good_body_gives_the_three_numbers() {
        assert_eq!(
            parse(r#"{"ping_ms":23.4,"download_mbps":48.21,"upload_mbps":11}"#),
            Ok(Report {
                ping_ms: 23.4,
                download_mbps: 48.21,
                upload_mbps: 11.0,
            })
        );
    }

    #[test]
    fn other_keys_are_ignored() {
        assert!(
            parse(r#"{"ping_ms":1,"download_mbps":2,"upload_mbps":3,"jitter_ms":"x","n":null}"#)
                .is_ok()
        );
    }

    #[test]
    fn the_edges_of_each_range_are_taken() {
        assert!(parse(r#"{"ping_ms":0,"download_mbps":0,"upload_mbps":0}"#).is_ok());
        assert!(parse(r#"{"ping_ms":60000,"download_mbps":100000,"upload_mbps":1e5}"#).is_ok());
        assert!(parse(r#"{"ping_ms":-0.0,"download_mbps":0,"upload_mbps":0}"#).is_ok());
    }

    #[test]
    fn a_body_that_is_not_an_object_is_refused() {
        for body in [
            "",
            "{",
            "[]",
            "null",
            "42",
            r#""text""#,
            "{\"ping_ms\":1e400}",
        ] {
            assert_eq!(
                parse(body),
                Err("The body is not a JSON object.".to_string()),
                "{body}"
            );
        }
    }

    #[test]
    fn the_message_names_the_field() {
        let cases = [
            (
                r#"{"download_mbps":1,"upload_mbps":1}"#,
                "ping_ms is missing.",
            ),
            (
                r#"{"ping_ms":1,"upload_mbps":1}"#,
                "download_mbps is missing.",
            ),
            (
                r#"{"ping_ms":1,"download_mbps":1}"#,
                "upload_mbps is missing.",
            ),
            (
                r#"{"ping_ms":"1","download_mbps":1,"upload_mbps":1}"#,
                "ping_ms must be a number.",
            ),
            (
                r#"{"ping_ms":1,"download_mbps":null,"upload_mbps":1}"#,
                "download_mbps must be a number.",
            ),
            (
                r#"{"ping_ms":1,"download_mbps":1,"upload_mbps":[1]}"#,
                "upload_mbps must be a number.",
            ),
            (
                r#"{"ping_ms":-1,"download_mbps":1,"upload_mbps":1}"#,
                "ping_ms must be from 0 to 60000.",
            ),
            (
                r#"{"ping_ms":60000.01,"download_mbps":1,"upload_mbps":1}"#,
                "ping_ms must be from 0 to 60000.",
            ),
            (
                r#"{"ping_ms":1,"download_mbps":100001,"upload_mbps":1}"#,
                "download_mbps must be from 0 to 100000.",
            ),
            (
                r#"{"ping_ms":1,"download_mbps":1,"upload_mbps":-0.5}"#,
                "upload_mbps must be from 0 to 100000.",
            ),
        ];
        for (body, want) in cases {
            assert_eq!(parse(body), Err(want.to_string()), "{body}");
        }
    }
}
