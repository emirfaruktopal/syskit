use std::fmt;

use serde::Serialize;
use serde_json::Value;

use crate::exec;
use crate::format;

const PRIORITIES: [&str; 8] = [
    "emerg", "alert", "crit", "err", "warning", "notice", "info", "debug",
];

#[derive(Serialize, Debug, PartialEq)]
pub struct Entry {
    pub time: String,
    pub timestamp_us: u64,
    pub priority: Option<&'static str>,
    pub unit: Option<String>,
    pub source: Option<String>,
    pub message: String,
}

#[derive(Serialize)]
#[serde(transparent)]
pub struct Entries(Vec<Entry>);

fn journalctl(args: &[&str]) -> Result<Entries, String> {
    let text = exec::run("journalctl", args, "systemd")?;
    parse_journal(&text).map(Entries)
}

/// Last `lines` entries of priority err or more severe from the current boot.
pub fn errors(lines: u32) -> Result<Entries, String> {
    let lines = lines.to_string();
    journalctl(&[
        "--priority=err",
        "--boot",
        "--output=json",
        "--no-pager",
        "--lines",
        &lines,
    ])
}

/// Last `lines` entries of one unit. An unknown unit yields no entries, as in journalctl.
pub fn service(unit: &str, lines: u32) -> Result<Entries, String> {
    // --unit=<value> keeps the unit name a single argument that cannot be read as an option.
    let unit = format!("--unit={unit}");
    let lines = lines.to_string();
    journalctl(&[&unit, "--output=json", "--no-pager", "--lines", &lines])
}

fn parse_journal(text: &str) -> Result<Vec<Entry>, String> {
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let record: Value = serde_json::from_str(line)
                .map_err(|e| format!("unexpected 'journalctl' output: {e}"))?;
            let field = |key: &str| record.get(key).and_then(field_text);
            let timestamp_us = field("__REALTIME_TIMESTAMP")
                .and_then(|t| t.parse::<u64>().ok())
                .ok_or("journal entry lacks __REALTIME_TIMESTAMP")?;
            Ok(Entry {
                time: utc_time(timestamp_us),
                timestamp_us,
                priority: field("PRIORITY")
                    .and_then(|p| p.parse::<usize>().ok())
                    .and_then(|p| PRIORITIES.get(p).copied()),
                unit: field("_SYSTEMD_UNIT"),
                source: field("SYSLOG_IDENTIFIER").or_else(|| field("_COMM")),
                message: field("MESSAGE").unwrap_or_default(),
            })
        })
        .collect()
}

/// journalctl encodes a field as a string, as an array of byte values when it is not valid
/// UTF-8, or as an array of either when the field occurs more than once.
fn field_text(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Array(items) if items.iter().all(Value::is_u64) => {
            let bytes: Vec<u8> = items
                .iter()
                .filter_map(|b| u8::try_from(b.as_u64()?).ok())
                .collect();
            Some(String::from_utf8_lossy(&bytes).into_owned())
        }
        Value::Array(items) => {
            let parts: Vec<String> = items.iter().filter_map(field_text).collect();
            (!parts.is_empty()).then(|| parts.join("\n"))
        }
        _ => None,
    }
}

/// Formats microseconds since the Unix epoch as UTC ISO 8601.
fn utc_time(us: u64) -> String {
    let secs = us / 1_000_000;
    let (days, rem) = ((secs / 86_400) as i64, secs % 86_400);
    // Civil-from-days conversion (proleptic Gregorian calendar), Howard Hinnant's algorithm.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

impl fmt::Display for Entries {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let rows: Vec<Vec<String>> = self
            .0
            .iter()
            .map(|e| {
                vec![
                    e.time.clone(),
                    e.priority.unwrap_or("-").to_string(),
                    e.source
                        .clone()
                        .or_else(|| e.unit.clone())
                        .unwrap_or_else(|| "-".into()),
                    e.message.replace(['\n', '\r', '\t'], " "),
                ]
            })
            .collect();
        f.write_str(&format::table(
            &["Time (UTC)", "Priority", "Source", "Message"],
            &rows,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_journal_entries() {
        let text = r#"{"__REALTIME_TIMESTAMP":"1797853425547887","PRIORITY":"3","SYSLOG_IDENTIFIER":"kernel","MESSAGE":"disk error"}
{"__REALTIME_TIMESTAMP":"1797853425000000","PRIORITY":"6","_COMM":"sshd","_SYSTEMD_UNIT":"ssh.service","MESSAGE":[104,105,255]}
"#;
        let entries = parse_journal(text).unwrap();
        assert_eq!(
            entries[0],
            Entry {
                time: "2026-12-21T11:43:45Z".into(),
                timestamp_us: 1_797_853_425_547_887,
                priority: Some("err"),
                unit: None,
                source: Some("kernel".into()),
                message: "disk error".into(),
            }
        );
        assert_eq!(entries[1].priority, Some("info"));
        assert_eq!(entries[1].source.as_deref(), Some("sshd"));
        assert_eq!(entries[1].unit.as_deref(), Some("ssh.service"));
        assert_eq!(entries[1].message, "hi\u{FFFD}");
    }

    #[test]
    fn rejects_entries_without_timestamp_or_invalid_json() {
        assert!(parse_journal(r#"{"MESSAGE":"x"}"#).is_err());
        assert!(parse_journal("-- No entries --").is_err());
        assert_eq!(parse_journal("").unwrap(), vec![]);
    }

    #[test]
    fn field_text_handles_journal_encodings() {
        assert_eq!(field_text(&json!("a")).as_deref(), Some("a"));
        assert_eq!(field_text(&json!([111, 107])).as_deref(), Some("ok"));
        assert_eq!(field_text(&json!(["a", "b"])).as_deref(), Some("a\nb"));
        assert_eq!(field_text(&json!(null)), None);
    }

    #[test]
    fn formats_utc_time() {
        assert_eq!(utc_time(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc_time(951_782_400_000_000), "2000-02-29T00:00:00Z");
        assert_eq!(utc_time(1_709_251_199_999_999), "2024-02-29T23:59:59Z");
        assert_eq!(utc_time(4_102_444_800_000_000), "2100-01-01T00:00:00Z");
    }

    #[test]
    fn table_flattens_multiline_messages() {
        let entry = Entry {
            time: "t".into(),
            timestamp_us: 0,
            priority: None,
            unit: Some("x.service".into()),
            source: None,
            message: "line1\nline2".into(),
        };
        let text = Entries(vec![entry]).to_string();
        assert!(
            text.lines()
                .nth(1)
                .unwrap()
                .ends_with("x.service  line1 line2"),
            "{text}"
        );
    }
}
