use std::fmt;
use std::io::Write;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::Value;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Debug,
    Info,
    Warn,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Json,
    Text,
}

pub type Field<'a> = (&'a str, Value);

#[derive(Clone)]
pub struct Log {
    inner: Arc<Inner>,
}

struct Inner {
    sink: Mutex<Box<dyn Write + Send>>,
    level: AtomicU8,
    format: AtomicU8,
}

impl Level {
    pub fn as_str(self) -> &'static str {
        match self {
            Level::Debug => "DEBUG",
            Level::Info => "INFO",
            Level::Warn => "WARN",
            Level::Error => "ERROR",
        }
    }

    fn from_u8(value: u8) -> Level {
        match value {
            0 => Level::Debug,
            1 => Level::Info,
            2 => Level::Warn,
            _ => Level::Error,
        }
    }
}

impl Log {
    pub fn new(sink: impl Write + Send + 'static) -> Log {
        Log {
            inner: Arc::new(Inner {
                sink: Mutex::new(Box::new(sink)),
                level: AtomicU8::new(Level::Info as u8),
                format: AtomicU8::new(Format::Json as u8),
            }),
        }
    }

    pub fn configure(&self, level: Level, format: Format) {
        self.inner.level.store(level as u8, Ordering::Relaxed);
        self.inner.format.store(format as u8, Ordering::Relaxed);
    }

    pub fn enabled(&self, level: Level) -> bool {
        level >= Level::from_u8(self.inner.level.load(Ordering::Relaxed))
    }

    pub fn debug(&self, msg: &str, fields: &[Field<'_>]) {
        self.write(Level::Debug, msg, fields);
    }

    pub fn info(&self, msg: &str, fields: &[Field<'_>]) {
        self.write(Level::Info, msg, fields);
    }

    pub fn warn(&self, msg: &str, fields: &[Field<'_>]) {
        self.write(Level::Warn, msg, fields);
    }

    pub fn error(&self, msg: &str, fields: &[Field<'_>]) {
        self.write(Level::Error, msg, fields);
    }

    pub fn write(&self, level: Level, msg: &str, fields: &[Field<'_>]) {
        if !self.enabled(level) {
            return;
        }
        let time = OffsetDateTime::now_utc()
            .format(&Rfc3339)
            .unwrap_or_default();
        let line = if self.inner.format.load(Ordering::Relaxed) == Format::Text as u8 {
            text_line(&time, level, msg, fields)
        } else {
            json_line(&time, level, msg, fields)
        };
        let mut sink = self
            .inner
            .sink
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let _ = sink.write_all(line.as_bytes());
        let _ = sink.flush();
    }
}

impl fmt::Debug for Log {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Log")
            .field(
                "level",
                &Level::from_u8(self.inner.level.load(Ordering::Relaxed)),
            )
            .finish_non_exhaustive()
    }
}

fn json_line(time: &str, level: Level, msg: &str, fields: &[Field<'_>]) -> String {
    let mut line = String::with_capacity(96);
    line.push('{');
    push_json_pair(&mut line, "time", &Value::from(time));
    line.push(',');
    push_json_pair(&mut line, "level", &Value::from(level.as_str()));
    line.push(',');
    push_json_pair(&mut line, "msg", &Value::from(msg));
    for (key, value) in fields {
        line.push(',');
        push_json_pair(&mut line, key, value);
    }
    line.push_str("}\n");
    line
}

fn push_json_pair(line: &mut String, key: &str, value: &Value) {
    line.push_str(&Value::from(key).to_string());
    line.push(':');
    line.push_str(&value.to_string());
}

fn text_line(time: &str, level: Level, msg: &str, fields: &[Field<'_>]) -> String {
    let mut line = format!(
        "time={time} level={} msg={}",
        level.as_str(),
        text_value(msg)
    );
    for (key, value) in fields {
        let value = match value {
            Value::String(text) => text_value(text),
            other => text_value(&other.to_string()),
        };
        line.push_str(&format!(" {}={value}", text_value(key)));
    }
    line.push('\n');
    line
}

fn text_value(text: &str) -> String {
    let plain = !text.is_empty()
        && text.chars().all(|character| {
            character.is_alphanumeric() || "-_./:@+,()[]%*#&!?'".contains(character)
        });
    if plain {
        text.to_string()
    } else {
        format!("{text:?}")
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[derive(Clone, Default)]
    struct Buffer(Arc<Mutex<Vec<u8>>>);

    impl Write for Buffer {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Buffer {
        fn text(&self) -> String {
            String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
        }
    }

    fn captured() -> (Log, Buffer) {
        let buffer = Buffer::default();
        (Log::new(buffer.clone()), buffer)
    }

    #[test]
    fn a_json_line_has_time_level_msg_then_the_fields_in_order() {
        let (log, buffer) = captured();
        log.info(
            "call",
            &[
                ("method", json!("GET")),
                ("status", json!(200)),
                ("a", json!(true)),
            ],
        );
        let text = buffer.text();
        assert!(text.ends_with('\n'));
        assert_eq!(text.lines().count(), 1);
        let line: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(line["level"], "INFO");
        assert_eq!(line["msg"], "call");
        assert_eq!(line["method"], "GET");
        assert_eq!(line["status"], 200);
        let time = line["time"].as_str().unwrap();
        assert!(OffsetDateTime::parse(time, &Rfc3339).is_ok(), "{time}");
        assert!(time.ends_with('Z'), "{time}");
        let keys: Vec<&str> = text
            .trim_start_matches('{')
            .split(',')
            .map(|pair| pair.split(':').next().unwrap().trim_matches('"'))
            .collect();
        assert_eq!(keys, ["time", "level", "msg", "method", "status", "a"]);
    }

    #[test]
    fn a_json_line_escapes_text() {
        let (log, buffer) = captured();
        log.error("exiting", &[("error", json!("A: x\nB: \"y\""))]);
        let line: Value = serde_json::from_str(&buffer.text()).unwrap();
        assert_eq!(line["error"], "A: x\nB: \"y\"");
        assert_eq!(buffer.text().lines().count(), 1);
    }

    #[test]
    fn lines_below_the_level_are_dropped() {
        let (log, buffer) = captured();
        log.debug("hidden", &[]);
        log.configure(Level::Warn, Format::Json);
        log.info("hidden", &[]);
        log.warn("shown", &[]);
        log.error("shown", &[]);
        let text = buffer.text();
        assert!(!text.contains("hidden"), "{text}");
        assert_eq!(text.lines().count(), 2);
        assert!(text.contains(r#""level":"WARN""#));
        assert!(text.contains(r#""level":"ERROR""#));
    }

    #[test]
    fn debug_is_written_at_level_debug() {
        let (log, buffer) = captured();
        log.configure(Level::Debug, Format::Json);
        log.debug("shown", &[]);
        assert!(buffer.text().contains(r#""level":"DEBUG""#));
    }

    #[test]
    fn a_text_line_is_for_a_person() {
        let (log, buffer) = captured();
        log.configure(Level::Info, Format::Text);
        log.info(
            "starting http server",
            &[
                ("addr", json!(":8080")),
                ("status", json!(200)),
                ("note", json!("two\nlines")),
            ],
        );
        let text = buffer.text();
        let line = text.strip_suffix('\n').unwrap();
        let (time, rest) = line.split_once(' ').unwrap();
        assert!(time.starts_with("time="));
        assert_eq!(
            rest,
            r#"level=INFO msg="starting http server" addr=:8080 status=200 note="two\nlines""#
        );
    }

    #[test]
    fn each_log_writes_to_its_own_sink() {
        let (first, first_buffer) = captured();
        let (second, second_buffer) = captured();
        first.info("first", &[]);
        second.info("second", &[]);
        assert!(first_buffer.text().contains("first") && !first_buffer.text().contains("second"));
        assert!(second_buffer.text().contains("second") && !second_buffer.text().contains("first"));
    }
}
