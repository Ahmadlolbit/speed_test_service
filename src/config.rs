use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::fmt;
use std::net::IpAddr;
use std::time::Duration;

use base64::Engine;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use ed25519_dalek::VerifyingKey;
use ipnet::IpNet;

use crate::log::{Format, Level};

pub type Vars = HashMap<String, String>;

pub fn vars_from_os(vars: impl IntoIterator<Item = (OsString, OsString)>) -> Vars {
    vars.into_iter()
        .map(|(key, value)| {
            (
                key.to_string_lossy().into_owned(),
                value.to_string_lossy().into_owned(),
            )
        })
        .collect()
}

pub const DEV_ISSUER: &str = "dev";
const MEBIBYTE: u64 = 1_048_576;
const DEFAULT_FILE_SIZES_MB: [u64; 10] = [1, 5, 10, 25, 50, 100, 200, 300, 500, 1024];
const LOCATION_PREFIX: &str = "SERVER_LOCATION_";
const DESCRIPTION_PREFIX: &str = "SERVER_DESCRIPTION_";
const MAX_SECONDS: u64 = 86_400;
const MAX_LEEWAY_SECONDS: u64 = 300;
const MAX_RETENTION_DAYS: u64 = 36_500;

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub http_addr: ListenAddr,
    pub log_level: Level,
    pub log_format: Format,
    pub metrics_addr: Option<ListenAddr>,
    pub server_id: String,
    pub server_location: Localized,
    pub server_description: Localized,
    pub trusted_proxies: Vec<IpNet>,
    pub token_public_keys: Vec<VerifyingKey>,
    pub token_issuers: Vec<String>,
    pub token_audience: String,
    pub token_leeway: Duration,
    pub dev_token_url: Option<String>,
    pub check_max_download_bytes: Option<u64>,
    pub check_max_upload_bytes: Option<u64>,
    pub check_max_transfers: Option<usize>,
    pub basic_auth: Option<BasicAuth>,
    pub download_file_sizes_mb: Vec<u64>,
    pub upload_max_bytes: u64,
    pub max_transfers: Option<usize>,
    pub stall_timeout: Option<Duration>,
    pub header_timeout: Duration,
    pub idle_timeout: Duration,
    pub shutdown_grace: Duration,
    pub database_url: Option<Secret>,
    pub results_retention_days: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListenAddr {
    pub host: String,
    pub port: u16,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Localized {
    pub default: String,
    pub languages: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BasicAuth {
    pub username: String,
    pub password: Secret,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invalid(pub Vec<String>);

impl Config {
    pub fn load(vars: &Vars) -> Result<Config, Invalid> {
        let mut loader = Loader {
            vars,
            problems: Vec::new(),
        };

        let config = Config {
            http_addr: loader.read("HTTP_ADDR", ListenAddr::any(8080), listen_addr),
            log_level: loader.read("LOG_LEVEL", Level::Info, level),
            log_format: loader.read("LOG_FORMAT", Format::Json, format),
            metrics_addr: loader.read("METRICS_ADDR", None, |raw| listen_addr(raw).map(Some)),
            server_id: loader
                .value("SERVER_ID")
                .or_else(|| loader.value("HOSTNAME"))
                .unwrap_or("speed-test")
                .to_string(),
            server_location: loader.localized("SERVER_LOCATION", LOCATION_PREFIX),
            server_description: loader.localized("SERVER_DESCRIPTION", DESCRIPTION_PREFIX),
            trusted_proxies: loader.read("TRUSTED_PROXIES", Vec::new(), trusted_proxies),
            token_public_keys: loader.read("TOKEN_PUBLIC_KEYS", Vec::new(), public_keys),
            token_issuers: loader.read("TOKEN_ISSUERS", Vec::new(), issuers),
            token_audience: loader.read("TOKEN_AUDIENCE", "speed-test".to_string(), text),
            token_leeway: loader.read(
                "TOKEN_LEEWAY_SECONDS",
                Duration::from_secs(10),
                leeway_seconds,
            ),
            dev_token_url: loader.read("DEV_TOKEN_URL", None, |raw| dev_token_url(raw).map(Some)),
            check_max_download_bytes: loader.read(
                "CHECK_MAX_DOWNLOAD_BYTES",
                Some(2_147_483_648),
                limit,
            ),
            check_max_upload_bytes: loader.read(
                "CHECK_MAX_UPLOAD_BYTES",
                Some(2_147_483_648),
                limit,
            ),
            check_max_transfers: loader.read("CHECK_MAX_TRANSFERS", Some(8), count_limit),
            basic_auth: loader.basic_auth(),
            download_file_sizes_mb: loader.read(
                "DOWNLOAD_FILE_SIZES_MB",
                DEFAULT_FILE_SIZES_MB.to_vec(),
                file_sizes,
            ),
            upload_max_bytes: loader.read("UPLOAD_MAX_BYTES", 16_777_216, above_zero),
            max_transfers: loader.read("MAX_TRANSFERS", None, count_limit),
            stall_timeout: loader.read(
                "STALL_TIMEOUT_SECONDS",
                Some(Duration::from_secs(30)),
                |raw| seconds(raw).map(|value| Some(value).filter(|value| !value.is_zero())),
            ),
            header_timeout: loader.read(
                "HEADER_TIMEOUT_SECONDS",
                Duration::from_secs(5),
                seconds_above_zero,
            ),
            idle_timeout: loader.read(
                "IDLE_TIMEOUT_SECONDS",
                Duration::from_secs(60),
                seconds_above_zero,
            ),
            shutdown_grace: loader.read("SHUTDOWN_GRACE_SECONDS", Duration::from_secs(25), seconds),
            database_url: loader.read("DATABASE_URL", None, |raw| database_url(raw).map(Some)),
            results_retention_days: loader.read("RESULTS_RETENTION_DAYS", None, retention_days),
        };

        if loader.problems.is_empty() {
            Ok(config)
        } else {
            Err(Invalid(loader.problems))
        }
    }
}

impl Config {
    pub fn load_database_url(vars: &Vars) -> Result<Option<Secret>, Invalid> {
        let mut loader = Loader {
            vars,
            problems: Vec::new(),
        };
        let url = loader.read("DATABASE_URL", None, |raw| database_url(raw).map(Some));
        if loader.problems.is_empty() {
            Ok(url)
        } else {
            Err(Invalid(loader.problems))
        }
    }
}

impl ListenAddr {
    pub fn any(port: u16) -> ListenAddr {
        ListenAddr {
            host: String::new(),
            port,
        }
    }
}

impl fmt::Display for ListenAddr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.host.contains(':') {
            write!(f, "[{}]:{}", self.host, self.port)
        } else {
            write!(f, "{}:{}", self.host, self.port)
        }
    }
}

impl Localized {
    pub fn pick<'a>(&'a self, languages: &[String]) -> &'a str {
        languages
            .iter()
            .find_map(|language| self.languages.get(language))
            .unwrap_or(&self.default)
    }
}

impl Secret {
    pub fn new(value: impl Into<String>) -> Secret {
        Secret(value.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(..)")
    }
}

impl fmt::Display for Invalid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.join("\n"))
    }
}

impl std::error::Error for Invalid {}

struct Loader<'a> {
    vars: &'a Vars,
    problems: Vec<String>,
}

impl Loader<'_> {
    fn value(&self, key: &str) -> Option<&str> {
        self.vars
            .get(key)
            .map(String::as_str)
            .filter(|value| !value.is_empty())
    }

    fn read<T>(
        &mut self,
        key: &str,
        fallback: T,
        parse: impl FnOnce(&str) -> Result<T, String>,
    ) -> T {
        let Some(raw) = self.value(key) else {
            return fallback;
        };
        match parse(raw) {
            Ok(value) => value,
            Err(reason) => {
                self.problems.push(format!("{key}: {reason}"));
                fallback
            }
        }
    }

    fn localized(&self, key: &str, prefix: &str) -> Localized {
        let mut keys: Vec<&String> = self.vars.keys().collect();
        keys.sort();
        let languages = keys
            .into_iter()
            .filter_map(|name| {
                let language = name.strip_prefix(prefix)?;
                let value = self.value(name)?;
                (!language.is_empty()).then(|| (language.to_lowercase(), value.to_string()))
            })
            .collect();
        Localized {
            default: self.value(key).unwrap_or_default().to_string(),
            languages,
        }
    }

    fn basic_auth(&mut self) -> Option<BasicAuth> {
        let username = self.value("BASIC_AUTH_USERNAME");
        let password = self.value("BASIC_AUTH_PASSWORD");
        match (username, password) {
            (Some(username), Some(password)) => Some(BasicAuth {
                username: username.to_string(),
                password: Secret::new(password),
            }),
            (None, None) => None,
            (Some(_), None) => {
                self.problems.push(
                    "BASIC_AUTH_PASSWORD: must be set when BASIC_AUTH_USERNAME is set".to_string(),
                );
                None
            }
            (None, Some(_)) => {
                self.problems.push(
                    "BASIC_AUTH_USERNAME: must be set when BASIC_AUTH_PASSWORD is set".to_string(),
                );
                None
            }
        }
    }
}

fn text(raw: &str) -> Result<String, String> {
    Ok(raw.to_string())
}

fn listen_addr(raw: &str) -> Result<ListenAddr, String> {
    let wrong = || "must be :port or host:port".to_string();
    let (host, port) = raw.rsplit_once(':').ok_or_else(wrong)?;
    if port.is_empty() || !port.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(wrong());
    }
    let port = port
        .parse::<u16>()
        .map_err(|_| "the port must be 0 to 65535".to_string())?;
    let host = match host.strip_prefix('[') {
        Some(inner) => {
            let inner = inner.strip_suffix(']').ok_or_else(wrong)?;
            inner
                .parse::<std::net::Ipv6Addr>()
                .map_err(|_| wrong())?
                .to_string()
        }
        None if host.contains([':', '[', ']']) || host.chars().any(char::is_whitespace) => {
            return Err(wrong());
        }
        None => host.to_string(),
    };
    Ok(ListenAddr { host, port })
}

fn level(raw: &str) -> Result<Level, String> {
    match raw.to_ascii_lowercase().as_str() {
        "debug" => Ok(Level::Debug),
        "info" => Ok(Level::Info),
        "warn" => Ok(Level::Warn),
        "error" => Ok(Level::Error),
        _ => Err("must be debug, info, warn or error".to_string()),
    }
}

fn format(raw: &str) -> Result<Format, String> {
    match raw {
        "json" => Ok(Format::Json),
        "text" => Ok(Format::Text),
        _ => Err("must be json or text".to_string()),
    }
}

fn entries(raw: &str) -> Result<Vec<&str>, String> {
    raw.split(',')
        .map(str::trim)
        .map(|entry| {
            if entry.is_empty() {
                Err("must be a comma list without empty entries".to_string())
            } else {
                Ok(entry)
            }
        })
        .collect()
}

fn trusted_proxies(raw: &str) -> Result<Vec<IpNet>, String> {
    entries(raw)?
        .into_iter()
        .map(|entry| {
            entry
                .parse::<IpNet>()
                .map(|net| net.trunc())
                .or_else(|_| entry.parse::<IpAddr>().map(IpNet::from))
                .map_err(|_| format!("{entry} is not an address or a CIDR range"))
        })
        .collect()
}

fn public_keys(raw: &str) -> Result<Vec<VerifyingKey>, String> {
    let engine = GeneralPurpose::new(
        &base64::alphabet::STANDARD,
        GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
    );
    entries(raw)?
        .into_iter()
        .enumerate()
        .map(|(index, entry)| {
            let position = index + 1;
            let bytes = engine
                .decode(entry)
                .map_err(|_| format!("key {position} is not base64"))?;
            let bytes: [u8; 32] = bytes
                .try_into()
                .map_err(|_| format!("key {position} is not 32 bytes"))?;
            let key = VerifyingKey::from_bytes(&bytes)
                .map_err(|_| format!("key {position} is not an Ed25519 public key"))?;
            if key.is_weak() {
                return Err(format!("key {position} is a weak key"));
            }
            Ok(key)
        })
        .collect()
}

fn issuers(raw: &str) -> Result<Vec<String>, String> {
    let issuers = entries(raw)?;
    if issuers.contains(&DEV_ISSUER) {
        return Err(format!(
            "{DEV_ISSUER} is kept for the tokens of the dev token route"
        ));
    }
    Ok(issuers.into_iter().map(str::to_string).collect())
}

fn whole_number(raw: &str) -> Result<u64, String> {
    if raw.is_empty() || !raw.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err("must be a whole number".to_string());
    }
    raw.parse::<u64>().map_err(|_| "is too large".to_string())
}

fn seconds(raw: &str) -> Result<Duration, String> {
    seconds_from_to(raw, 0, MAX_SECONDS)
}

fn seconds_above_zero(raw: &str) -> Result<Duration, String> {
    seconds_from_to(raw, 1, MAX_SECONDS)
}

fn leeway_seconds(raw: &str) -> Result<Duration, String> {
    seconds_from_to(raw, 0, MAX_LEEWAY_SECONDS)
}

fn seconds_from_to(raw: &str, lowest: u64, highest: u64) -> Result<Duration, String> {
    match whole_number(raw) {
        Ok(value) if (lowest..=highest).contains(&value) => Ok(Duration::from_secs(value)),
        _ => Err(format!(
            "must be a whole number of seconds from {lowest} to {highest}"
        )),
    }
}

fn retention_days(raw: &str) -> Result<Option<u64>, String> {
    match whole_number(raw) {
        Ok(value) if value <= MAX_RETENTION_DAYS => Ok(Some(value).filter(|value| *value > 0)),
        _ => Err(format!(
            "must be a whole number of days from 0 to {MAX_RETENTION_DAYS}"
        )),
    }
}

fn above_zero(raw: &str) -> Result<u64, String> {
    match whole_number(raw) {
        Ok(value) if value > 0 => Ok(value),
        _ => Err("must be a whole number above 0".to_string()),
    }
}

fn limit(raw: &str) -> Result<Option<u64>, String> {
    whole_number(raw)
        .map(|value| Some(value).filter(|value| *value > 0))
        .map_err(|_| "must be a whole number, 0 for no limit".to_string())
}

fn count_limit(raw: &str) -> Result<Option<usize>, String> {
    let value = limit(raw)?;
    value
        .map(usize::try_from)
        .transpose()
        .map_err(|_| "is too large".to_string())
}

fn dev_token_url(raw: &str) -> Result<String, String> {
    let lower = raw.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("http://")
        .or_else(|| lower.strip_prefix("https://"));
    let trimmed = raw.trim_end_matches('/');
    let authority = rest.map_or("", |rest| rest.split(['/', '?', '#']).next().unwrap_or(""));
    if authority.contains('@') {
        return Err("must not hold a login".to_string());
    }
    match rest {
        Some(rest)
            if !rest.trim_end_matches('/').is_empty()
                && !rest.starts_with('/')
                && !raw.chars().any(char::is_whitespace) =>
        {
            Ok(trimmed.to_string())
        }
        _ => Err("must be an http:// or https:// address".to_string()),
    }
}

fn file_sizes(raw: &str) -> Result<Vec<u64>, String> {
    let mut sizes = Vec::new();
    for entry in entries(raw)? {
        let size = match whole_number(entry) {
            Ok(size) if size > 0 => size,
            _ => return Err(format!("{entry} is not a whole number above 0")),
        };
        if size.checked_mul(MEBIBYTE).is_none() {
            return Err(format!("{entry} is too large"));
        }
        if sizes.contains(&size) {
            return Err(format!("{entry} is listed twice"));
        }
        sizes.push(size);
    }
    Ok(sizes)
}

fn database_url(raw: &str) -> Result<Secret, String> {
    if raw.starts_with("postgres://") || raw.starts_with("postgresql://") {
        Ok(Secret::new(raw))
    } else {
        Err("must start with postgres:// or postgresql://".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "11qYAYKxCrfVS/7TyWQHOg7hcvPapiMlrwIaaPcHURo=";

    fn vars(pairs: &[(&str, &str)]) -> Vars {
        pairs
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    }

    fn load(pairs: &[(&str, &str)]) -> Result<Config, Invalid> {
        Config::load(&vars(pairs))
    }

    fn loaded(pairs: &[(&str, &str)]) -> Config {
        load(pairs).unwrap_or_else(|invalid| panic!("{invalid}"))
    }

    fn problems(pairs: &[(&str, &str)]) -> Vec<String> {
        match load(pairs) {
            Ok(config) => panic!("loaded {config:?}"),
            Err(Invalid(problems)) => problems,
        }
    }

    fn problem(pairs: &[(&str, &str)]) -> String {
        let problems = problems(pairs);
        assert_eq!(problems.len(), 1, "{problems:?}");
        problems[0].clone()
    }

    #[test]
    fn no_settings_give_the_defaults() {
        let config = loaded(&[]);
        assert_eq!(config.http_addr, ListenAddr::any(8080));
        assert_eq!(config.log_level, Level::Info);
        assert_eq!(config.log_format, Format::Json);
        assert_eq!(config.metrics_addr, None);
        assert_eq!(config.server_id, "speed-test");
        assert_eq!(config.server_location, Localized::default());
        assert_eq!(config.server_description, Localized::default());
        assert!(config.trusted_proxies.is_empty());
        assert!(config.token_public_keys.is_empty());
        assert!(config.token_issuers.is_empty());
        assert_eq!(config.token_audience, "speed-test");
        assert_eq!(config.token_leeway, Duration::from_secs(10));
        assert_eq!(config.dev_token_url, None);
        assert_eq!(config.check_max_download_bytes, Some(2_147_483_648));
        assert_eq!(config.check_max_upload_bytes, Some(2_147_483_648));
        assert_eq!(config.check_max_transfers, Some(8));
        assert_eq!(config.basic_auth, None);
        assert_eq!(
            config.download_file_sizes_mb,
            vec![1, 5, 10, 25, 50, 100, 200, 300, 500, 1024]
        );
        assert_eq!(config.upload_max_bytes, 16_777_216);
        assert_eq!(config.max_transfers, None);
        assert_eq!(config.stall_timeout, Some(Duration::from_secs(30)));
        assert_eq!(config.header_timeout, Duration::from_secs(5));
        assert_eq!(config.idle_timeout, Duration::from_secs(60));
        assert_eq!(config.shutdown_grace, Duration::from_secs(25));
        assert_eq!(config.database_url, None);
        assert_eq!(config.results_retention_days, None);
    }

    #[test]
    fn an_empty_value_counts_as_not_set() {
        let keys = [
            "HTTP_ADDR",
            "LOG_LEVEL",
            "LOG_FORMAT",
            "METRICS_ADDR",
            "SERVER_ID",
            "SERVER_LOCATION",
            "SERVER_LOCATION_AR",
            "TRUSTED_PROXIES",
            "TOKEN_PUBLIC_KEYS",
            "TOKEN_ISSUERS",
            "TOKEN_AUDIENCE",
            "TOKEN_LEEWAY_SECONDS",
            "DEV_TOKEN_URL",
            "CHECK_MAX_DOWNLOAD_BYTES",
            "CHECK_MAX_UPLOAD_BYTES",
            "CHECK_MAX_TRANSFERS",
            "BASIC_AUTH_USERNAME",
            "BASIC_AUTH_PASSWORD",
            "DOWNLOAD_FILE_SIZES_MB",
            "UPLOAD_MAX_BYTES",
            "MAX_TRANSFERS",
            "STALL_TIMEOUT_SECONDS",
            "HEADER_TIMEOUT_SECONDS",
            "IDLE_TIMEOUT_SECONDS",
            "SHUTDOWN_GRACE_SECONDS",
            "DATABASE_URL",
            "RESULTS_RETENTION_DAYS",
        ];
        let empty: Vec<(&str, &str)> = keys.iter().map(|key| (*key, "")).collect();
        assert_eq!(loaded(&empty), loaded(&[]));
    }

    #[cfg(unix)]
    #[test]
    fn a_value_that_is_not_utf8_is_read_lossily_and_fails_its_rule() {
        use std::os::unix::ffi::OsStringExt;

        let garbled = OsString::from_vec(vec![b'A', 0xff, b'B']);
        let vars = vars_from_os([(OsString::from("TOKEN_PUBLIC_KEYS"), garbled)]);
        assert_eq!(vars["TOKEN_PUBLIC_KEYS"], "A\u{fffd}B");
        assert_eq!(
            Config::load(&vars),
            Err(Invalid(vec![
                "TOKEN_PUBLIC_KEYS: key 1 is not base64".to_string()
            ]))
        );
    }

    #[test]
    fn unknown_keys_are_ignored() {
        assert_eq!(loaded(&[("SOMETHING_ELSE", "x")]), loaded(&[]));
    }

    #[test]
    fn every_bad_value_is_named_together_in_key_order_of_the_table() {
        assert_eq!(
            problems(&[
                ("LOG_LEVEL", "loud"),
                ("HTTP_ADDR", "8080"),
                ("UPLOAD_MAX_BYTES", "0"),
            ]),
            vec![
                "HTTP_ADDR: must be :port or host:port",
                "LOG_LEVEL: must be debug, info, warn or error",
                "UPLOAD_MAX_BYTES: must be a whole number above 0",
            ]
        );
    }

    #[test]
    fn invalid_joins_one_line_per_value() {
        let invalid = Invalid(vec!["A: x".to_string(), "B: y".to_string()]);
        assert_eq!(invalid.to_string(), "A: x\nB: y");
    }

    #[test]
    fn http_addr_takes_a_port_or_a_host_and_a_port() {
        let cases = [
            (":9000", ListenAddr::any(9000)),
            (
                "127.0.0.1:9000",
                ListenAddr {
                    host: "127.0.0.1".into(),
                    port: 9000,
                },
            ),
            (
                "localhost:0",
                ListenAddr {
                    host: "localhost".into(),
                    port: 0,
                },
            ),
            (
                "[::1]:9000",
                ListenAddr {
                    host: "::1".into(),
                    port: 9000,
                },
            ),
        ];
        for (raw, want) in cases {
            assert_eq!(loaded(&[("HTTP_ADDR", raw)]).http_addr, want, "{raw}");
        }
    }

    #[test]
    fn http_addr_refuses_anything_else() {
        for raw in [
            "8080",
            "host",
            ":",
            ":http",
            "::1:8080",
            "[::1:8080",
            "[nope]:80",
            "a b:80",
            ":-1",
        ] {
            assert_eq!(
                problem(&[("HTTP_ADDR", raw)]),
                "HTTP_ADDR: must be :port or host:port",
                "{raw}"
            );
        }
        assert_eq!(
            problem(&[("HTTP_ADDR", ":65536")]),
            "HTTP_ADDR: the port must be 0 to 65535"
        );
    }

    #[test]
    fn listen_addr_is_written_back_as_host_and_port() {
        assert_eq!(ListenAddr::any(8080).to_string(), ":8080");
        assert_eq!(
            listen_addr("[::1]:80").map(|addr| addr.to_string()),
            Ok("[::1]:80".to_string())
        );
        assert_eq!(
            listen_addr("example.com:80").map(|addr| addr.to_string()),
            Ok("example.com:80".to_string())
        );
    }

    #[test]
    fn log_level_takes_four_names_in_any_case() {
        let cases = [
            ("debug", Level::Debug),
            ("INFO", Level::Info),
            ("Warn", Level::Warn),
            ("error", Level::Error),
        ];
        for (raw, want) in cases {
            assert_eq!(loaded(&[("LOG_LEVEL", raw)]).log_level, want, "{raw}");
        }
        assert_eq!(
            problem(&[("LOG_LEVEL", "warning")]),
            "LOG_LEVEL: must be debug, info, warn or error"
        );
    }

    #[test]
    fn log_format_is_json_or_text() {
        assert_eq!(loaded(&[("LOG_FORMAT", "text")]).log_format, Format::Text);
        assert_eq!(loaded(&[("LOG_FORMAT", "json")]).log_format, Format::Json);
        assert_eq!(
            problem(&[("LOG_FORMAT", "xml")]),
            "LOG_FORMAT: must be json or text"
        );
    }

    #[test]
    fn metrics_addr_follows_the_rule_of_http_addr() {
        assert_eq!(
            loaded(&[("METRICS_ADDR", ":9090")]).metrics_addr,
            Some(ListenAddr::any(9090))
        );
        assert_eq!(
            problem(&[("METRICS_ADDR", "9090")]),
            "METRICS_ADDR: must be :port or host:port"
        );
    }

    #[test]
    fn server_id_falls_back_to_hostname_then_speed_test() {
        assert_eq!(loaded(&[("HOSTNAME", "pod-1")]).server_id, "pod-1");
        assert_eq!(
            loaded(&[("HOSTNAME", "pod-1"), ("SERVER_ID", "server-a")]).server_id,
            "server-a"
        );
        assert_eq!(loaded(&[("HOSTNAME", "")]).server_id, "speed-test");
    }

    #[test]
    fn server_texts_are_read_per_language_in_lower_case() {
        let config = loaded(&[
            ("SERVER_LOCATION", "Example City"),
            ("SERVER_LOCATION_AR", "مدينة تجريبية"),
            ("SERVER_LOCATION_ckb", "شاری تاقیکاری"),
            ("SERVER_LOCATION_", "ignored"),
            ("SERVER_DESCRIPTION_EN", "Main"),
        ]);
        assert_eq!(config.server_location.default, "Example City");
        assert_eq!(
            config.server_location.languages,
            BTreeMap::from([
                ("ar".to_string(), "مدينة تجريبية".to_string()),
                ("ckb".to_string(), "شاری تاقیکاری".to_string()),
            ])
        );
        assert_eq!(config.server_description.default, "");
        assert_eq!(
            config.server_description.languages,
            BTreeMap::from([("en".to_string(), "Main".to_string())])
        );
    }

    #[test]
    fn a_localized_text_picks_the_first_language_it_has() {
        let location = loaded(&[
            ("SERVER_LOCATION", "Example City"),
            ("SERVER_LOCATION_AR", "مدينة تجريبية"),
        ])
        .server_location;
        assert_eq!(
            location.pick(&["fr".to_string(), "ar".to_string()]),
            "مدينة تجريبية"
        );
        assert_eq!(location.pick(&["fr".to_string()]), "Example City");
        assert_eq!(location.pick(&[]), "Example City");
    }

    #[test]
    fn trusted_proxies_take_addresses_and_ranges_of_both_families() {
        let config = loaded(&[(
            "TRUSTED_PROXIES",
            "203.0.113.7, 203.0.113.0/24,2001:db8::1,2001:db8::/32, 10.1.2.3/8",
        )]);
        let want: Vec<IpNet> = [
            "203.0.113.7/32",
            "203.0.113.0/24",
            "2001:db8::1/128",
            "2001:db8::/32",
            "10.0.0.0/8",
        ]
        .iter()
        .map(|net| net.parse().unwrap())
        .collect();
        assert_eq!(config.trusted_proxies, want);
    }

    #[test]
    fn trusted_proxies_name_a_bad_entry() {
        assert_eq!(
            problem(&[("TRUSTED_PROXIES", "203.0.113.7,proxy")]),
            "TRUSTED_PROXIES: proxy is not an address or a CIDR range"
        );
        assert_eq!(
            problem(&[("TRUSTED_PROXIES", "203.0.113.0/33")]),
            "TRUSTED_PROXIES: 203.0.113.0/33 is not an address or a CIDR range"
        );
        assert_eq!(
            problem(&[("TRUSTED_PROXIES", "203.0.113.7,,")]),
            "TRUSTED_PROXIES: must be a comma list without empty entries"
        );
    }

    #[test]
    fn token_public_keys_are_base64_of_32_byte_ed25519_keys() {
        let unpadded = KEY.trim_end_matches('=');
        let config = loaded(&[("TOKEN_PUBLIC_KEYS", &format!("{KEY}, {unpadded}"))]);
        assert_eq!(config.token_public_keys.len(), 2);
        assert_eq!(config.token_public_keys[0], config.token_public_keys[1]);
    }

    #[test]
    fn token_public_keys_name_the_bad_key_by_position() {
        assert_eq!(
            problem(&[("TOKEN_PUBLIC_KEYS", &format!("{KEY},not base64!"))]),
            "TOKEN_PUBLIC_KEYS: key 2 is not base64"
        );
        assert_eq!(
            problem(&[("TOKEN_PUBLIC_KEYS", "AAAA")]),
            "TOKEN_PUBLIC_KEYS: key 1 is not 32 bytes"
        );
    }

    #[test]
    fn token_public_keys_refuse_a_point_off_the_curve() {
        let engine = base64::engine::general_purpose::STANDARD;
        let off_curve = (0u8..=255)
            .map(|first| {
                let mut bytes = [0u8; 32];
                bytes[0] = first;
                bytes[31] = 0x7f;
                bytes
            })
            .find(|bytes| VerifyingKey::from_bytes(bytes).is_err())
            .expect("an encoding that is not a point");
        assert_eq!(
            problem(&[("TOKEN_PUBLIC_KEYS", &engine.encode(off_curve))]),
            "TOKEN_PUBLIC_KEYS: key 1 is not an Ed25519 public key"
        );
    }

    #[test]
    fn token_public_keys_refuse_a_weak_key() {
        let engine = base64::engine::general_purpose::STANDARD;
        let zeros = engine.encode([0u8; 32]);
        assert_eq!(
            problem(&[("TOKEN_PUBLIC_KEYS", &format!("{KEY},{zeros}"))]),
            "TOKEN_PUBLIC_KEYS: key 2 is a weak key"
        );
        let mut identity = [0u8; 32];
        identity[0] = 1;
        let identity = engine.encode(identity);
        assert_eq!(
            problem(&[("TOKEN_PUBLIC_KEYS", &format!("{KEY},{identity}"))]),
            "TOKEN_PUBLIC_KEYS: key 2 is a weak key"
        );
    }

    #[test]
    fn token_leeway_stops_at_five_minutes() {
        assert_eq!(
            loaded(&[("TOKEN_LEEWAY_SECONDS", "300")]).token_leeway,
            Duration::from_secs(300)
        );
        for raw in ["301", "86400", "18446744073709551615"] {
            assert_eq!(
                problem(&[("TOKEN_LEEWAY_SECONDS", raw)]),
                "TOKEN_LEEWAY_SECONDS: must be a whole number of seconds from 0 to 300",
                "{raw}"
            );
        }
    }

    #[test]
    fn settings_in_seconds_stop_at_one_day() {
        let keys = [
            ("STALL_TIMEOUT_SECONDS", 0),
            ("SHUTDOWN_GRACE_SECONDS", 0),
            ("HEADER_TIMEOUT_SECONDS", 1),
            ("IDLE_TIMEOUT_SECONDS", 1),
        ];
        for (key, lowest) in keys {
            assert_eq!(
                loaded(&[(key, "86400")]),
                loaded(&[]).with_seconds(key, Duration::from_secs(86_400)),
                "{key}"
            );
            for raw in ["86401", "18446744073709551615", "99999999999999999999"] {
                assert_eq!(
                    problem(&[(key, raw)]),
                    format!("{key}: must be a whole number of seconds from {lowest} to 86400"),
                    "{key}={raw}"
                );
            }
        }
    }

    #[test]
    fn results_retention_days_stop_at_a_hundred_years() {
        assert_eq!(
            loaded(&[("RESULTS_RETENTION_DAYS", "36500")]).results_retention_days,
            Some(36_500)
        );
        for raw in ["36501", "18446744073709551615"] {
            assert_eq!(
                problem(&[("RESULTS_RETENTION_DAYS", raw)]),
                "RESULTS_RETENTION_DAYS: must be a whole number of days from 0 to 36500"
            );
        }
    }

    impl Config {
        fn with_seconds(mut self, key: &str, value: Duration) -> Config {
            match key {
                "STALL_TIMEOUT_SECONDS" => self.stall_timeout = Some(value),
                "SHUTDOWN_GRACE_SECONDS" => self.shutdown_grace = value,
                "HEADER_TIMEOUT_SECONDS" => self.header_timeout = value,
                "IDLE_TIMEOUT_SECONDS" => self.idle_timeout = value,
                _ => panic!("{key} is not counted in seconds"),
            }
            self
        }
    }

    #[test]
    fn token_issuers_audience_and_leeway() {
        let config = loaded(&[
            ("TOKEN_ISSUERS", "brand-a, brand-b"),
            ("TOKEN_AUDIENCE", "speed"),
            ("TOKEN_LEEWAY_SECONDS", "0"),
        ]);
        assert_eq!(config.token_issuers, vec!["brand-a", "brand-b"]);
        assert_eq!(config.token_audience, "speed");
        assert_eq!(config.token_leeway, Duration::ZERO);
        assert_eq!(
            problem(&[("TOKEN_LEEWAY_SECONDS", "-1")]),
            "TOKEN_LEEWAY_SECONDS: must be a whole number of seconds from 0 to 300"
        );
        assert_eq!(
            problem(&[("TOKEN_ISSUERS", "brand-a,")]),
            "TOKEN_ISSUERS: must be a comma list without empty entries"
        );
    }

    #[test]
    fn token_issuers_may_not_list_the_dev_issuer() {
        assert_eq!(
            problem(&[("TOKEN_ISSUERS", "brand-a, dev")]),
            "TOKEN_ISSUERS: dev is kept for the tokens of the dev token route"
        );
        assert_eq!(
            loaded(&[("TOKEN_ISSUERS", "brand-a,dev-2,Dev")]).token_issuers,
            vec!["brand-a", "dev-2", "Dev"]
        );
    }

    #[test]
    fn dev_token_url_may_not_hold_a_login() {
        for raw in [
            "https://user:pw@speedtest.example.com",
            "https://user@speedtest.example.com/base",
            "http://@127.0.0.1:8080",
        ] {
            let problem = problem(&[("DEV_TOKEN_URL", raw)]);
            assert_eq!(problem, "DEV_TOKEN_URL: must not hold a login", "{raw}");
            assert!(!problem.contains("pw"));
        }
        assert_eq!(
            loaded(&[("DEV_TOKEN_URL", "https://speedtest.example.com/a@b")])
                .dev_token_url
                .as_deref(),
            Some("https://speedtest.example.com/a@b")
        );
    }

    #[test]
    fn dev_token_url_is_an_http_address_without_the_slash_at_the_end() {
        let cases = [
            (
                "https://speedtest.example.com/",
                "https://speedtest.example.com",
            ),
            ("http://127.0.0.1:8080", "http://127.0.0.1:8080"),
            (
                "HTTPS://speedtest.example.com//",
                "HTTPS://speedtest.example.com",
            ),
            (
                "https://speedtest.example.com/base/",
                "https://speedtest.example.com/base",
            ),
        ];
        for (raw, want) in cases {
            assert_eq!(
                loaded(&[("DEV_TOKEN_URL", raw)]).dev_token_url.as_deref(),
                Some(want),
                "{raw}"
            );
        }
        for raw in [
            "speedtest.example.com",
            "ftp://speedtest.example.com",
            "https://",
            "https:///x",
            "https://a b",
        ] {
            assert_eq!(
                problem(&[("DEV_TOKEN_URL", raw)]),
                "DEV_TOKEN_URL: must be an http:// or https:// address",
                "{raw}"
            );
        }
    }

    #[test]
    fn check_limits_take_zero_as_no_limit() {
        let config = loaded(&[
            ("CHECK_MAX_DOWNLOAD_BYTES", "0"),
            ("CHECK_MAX_UPLOAD_BYTES", "1024"),
            ("CHECK_MAX_TRANSFERS", "0"),
        ]);
        assert_eq!(config.check_max_download_bytes, None);
        assert_eq!(config.check_max_upload_bytes, Some(1024));
        assert_eq!(config.check_max_transfers, None);
        assert_eq!(
            problem(&[("CHECK_MAX_TRANSFERS", "eight")]),
            "CHECK_MAX_TRANSFERS: must be a whole number, 0 for no limit"
        );
        assert_eq!(
            problem(&[("CHECK_MAX_DOWNLOAD_BYTES", "1.5")]),
            "CHECK_MAX_DOWNLOAD_BYTES: must be a whole number, 0 for no limit"
        );
    }

    #[test]
    fn basic_auth_needs_both_or_neither_as_in_go() {
        let config = loaded(&[
            ("BASIC_AUTH_USERNAME", "user"),
            ("BASIC_AUTH_PASSWORD", "pass"),
        ]);
        assert_eq!(
            config.basic_auth,
            Some(BasicAuth {
                username: "user".into(),
                password: Secret::new("pass"),
            })
        );
        assert_eq!(
            problem(&[("BASIC_AUTH_USERNAME", "user")]),
            "BASIC_AUTH_PASSWORD: must be set when BASIC_AUTH_USERNAME is set"
        );
        assert_eq!(
            problem(&[("BASIC_AUTH_PASSWORD", "pass")]),
            "BASIC_AUTH_USERNAME: must be set when BASIC_AUTH_PASSWORD is set"
        );
    }

    #[test]
    fn secrets_stay_out_of_debug_output() {
        let config = loaded(&[
            ("BASIC_AUTH_USERNAME", "user"),
            ("BASIC_AUTH_PASSWORD", "hunter2"),
            ("DATABASE_URL", "postgres://app:hunter3@db/speed"),
        ]);
        let printed = format!("{config:?}");
        assert!(!printed.contains("hunter2"), "{printed}");
        assert!(!printed.contains("hunter3"), "{printed}");
    }

    #[test]
    fn download_file_sizes_keep_their_order() {
        assert_eq!(
            loaded(&[("DOWNLOAD_FILE_SIZES_MB", "10, 1,2048")]).download_file_sizes_mb,
            vec![10, 1, 2048]
        );
    }

    #[test]
    fn download_file_sizes_refuse_zero_repeats_and_text() {
        let cases = [
            (
                "1,0",
                "DOWNLOAD_FILE_SIZES_MB: 0 is not a whole number above 0",
            ),
            ("1,5,1", "DOWNLOAD_FILE_SIZES_MB: 1 is listed twice"),
            (
                "1,big",
                "DOWNLOAD_FILE_SIZES_MB: big is not a whole number above 0",
            ),
            (
                "-1",
                "DOWNLOAD_FILE_SIZES_MB: -1 is not a whole number above 0",
            ),
            (
                "1,,5",
                "DOWNLOAD_FILE_SIZES_MB: must be a comma list without empty entries",
            ),
            (
                "18446744073709551615",
                "DOWNLOAD_FILE_SIZES_MB: 18446744073709551615 is too large",
            ),
        ];
        for (raw, want) in cases {
            assert_eq!(problem(&[("DOWNLOAD_FILE_SIZES_MB", raw)]), want, "{raw}");
        }
    }

    #[test]
    fn upload_max_bytes_is_above_zero() {
        assert_eq!(loaded(&[("UPLOAD_MAX_BYTES", "1")]).upload_max_bytes, 1);
        assert_eq!(
            problem(&[("UPLOAD_MAX_BYTES", "0")]),
            "UPLOAD_MAX_BYTES: must be a whole number above 0"
        );
    }

    #[test]
    fn max_transfers_and_stall_take_zero_as_off() {
        let config = loaded(&[("MAX_TRANSFERS", "3"), ("STALL_TIMEOUT_SECONDS", "0")]);
        assert_eq!(config.max_transfers, Some(3));
        assert_eq!(config.stall_timeout, None);
        assert_eq!(
            loaded(&[("STALL_TIMEOUT_SECONDS", "7")]).stall_timeout,
            Some(Duration::from_secs(7))
        );
        assert_eq!(loaded(&[("MAX_TRANSFERS", "0")]).max_transfers, None);
    }

    #[test]
    fn header_and_idle_timeouts_are_above_zero() {
        let config = loaded(&[
            ("HEADER_TIMEOUT_SECONDS", "1"),
            ("IDLE_TIMEOUT_SECONDS", "2"),
        ]);
        assert_eq!(config.header_timeout, Duration::from_secs(1));
        assert_eq!(config.idle_timeout, Duration::from_secs(2));
        assert_eq!(
            problems(&[
                ("HEADER_TIMEOUT_SECONDS", "0"),
                ("IDLE_TIMEOUT_SECONDS", "x")
            ]),
            vec![
                "HEADER_TIMEOUT_SECONDS: must be a whole number of seconds from 1 to 86400",
                "IDLE_TIMEOUT_SECONDS: must be a whole number of seconds from 1 to 86400",
            ]
        );
    }

    #[test]
    fn shutdown_grace_may_be_zero() {
        assert_eq!(
            loaded(&[("SHUTDOWN_GRACE_SECONDS", "0")]).shutdown_grace,
            Duration::ZERO
        );
        assert_eq!(
            problem(&[("SHUTDOWN_GRACE_SECONDS", "soon")]),
            "SHUTDOWN_GRACE_SECONDS: must be a whole number of seconds from 0 to 86400"
        );
    }

    #[test]
    fn database_url_names_postgres_and_hides_the_value_on_error() {
        for raw in ["postgres://db/speed", "postgresql://db/speed"] {
            assert_eq!(
                loaded(&[("DATABASE_URL", raw)])
                    .database_url
                    .map(|url| url.expose().to_string()),
                Some(raw.to_string())
            );
        }
        let reason = problem(&[("DATABASE_URL", "mysql://root:hunter2@db")]);
        assert_eq!(
            reason,
            "DATABASE_URL: must start with postgres:// or postgresql://"
        );
    }

    #[test]
    fn the_database_url_is_read_alone_for_migrate() {
        let url = Config::load_database_url(&vars(&[
            ("DATABASE_URL", "postgres://db/speed"),
            ("HTTP_ADDR", "bad"),
        ]))
        .unwrap();
        assert_eq!(
            url.map(|url| url.expose().to_string()),
            Some("postgres://db/speed".to_string())
        );
        assert_eq!(Config::load_database_url(&vars(&[])), Ok(None));
        assert_eq!(
            Config::load_database_url(&vars(&[("DATABASE_URL", "mysql://db")])),
            Err(Invalid(vec![
                "DATABASE_URL: must start with postgres:// or postgresql://".to_string()
            ]))
        );
    }

    #[test]
    fn results_retention_days_take_zero_as_keep_everything() {
        assert_eq!(
            loaded(&[("RESULTS_RETENTION_DAYS", "30")]).results_retention_days,
            Some(30)
        );
        assert_eq!(
            loaded(&[("RESULTS_RETENTION_DAYS", "0")]).results_retention_days,
            None
        );
        assert_eq!(
            problem(&[("RESULTS_RETENTION_DAYS", "a month")]),
            "RESULTS_RETENTION_DAYS: must be a whole number of days from 0 to 36500"
        );
    }
}
