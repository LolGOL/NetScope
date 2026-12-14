use super::{Category, Incident, Overview, Phase, Row};
use serde::{Deserialize, Serialize};
use std::{
    fmt::Write as _,
    fs::{self, File, OpenOptions},
    io::{Read, Write as _},
    path::{Path, PathBuf},
    sync::Mutex,
};

const FILE_LIMIT: u64 = 8 * 1024 * 1024;
const STORE_LIMIT: usize = 24;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Format {
    Json,
    Markdown,
    Csv,
}

impl Format {
    fn extension(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Markdown => "md",
            Self::Csv => "csv",
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Listing {
    incidents: Vec<Overview>,
    invalid: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Export {
    path: String,
    bytes: usize,
}

pub(crate) struct Store {
    root: PathBuf,
    io: Mutex<()>,
}

impl Store {
    pub(crate) fn new(root: PathBuf) -> Self {
        Self {
            root,
            io: Mutex::new(()),
        }
    }

    fn folder(&self) -> PathBuf {
        self.root.join("incidents")
    }

    fn lock_writes(&self) -> Result<File, &'static str> {
        fs::create_dir_all(&self.root).map_err(|_| "Cannot create the NetScope data folder.")?;
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.root.join("incident.lock"))
            .map_err(|_| "Cannot open the incident storage lock.")?;
        file.try_lock()
            .map_err(|_| "Another NetScope instance is writing an incident. Try again.")?;
        Ok(file)
    }

    fn files(&self) -> Result<Vec<PathBuf>, &'static str> {
        let paths = match fs::read_dir(self.folder()) {
            Ok(paths) => paths,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(_) => return Err("Cannot read incident storage."),
        };
        let mut files = Vec::with_capacity(STORE_LIMIT);
        for entry in paths {
            let entry = entry.map_err(|_| "Cannot read incident storage.")?;
            let path = entry.path();
            if path.extension().and_then(|value| value.to_str()) == Some("json")
                && path
                    .file_stem()
                    .and_then(|value| value.to_str())
                    .is_some_and(valid_id)
            {
                if files.len() == STORE_LIMIT {
                    break;
                }
                files.push(path);
            }
        }
        Ok(files)
    }

    pub(crate) fn list(&self) -> Result<Listing, &'static str> {
        let _guard = self
            .io
            .lock()
            .map_err(|_| "Incident storage unavailable.")?;
        let mut incidents = Vec::new();
        let mut invalid = Vec::new();
        for path in self.files()? {
            let id = path.file_stem().and_then(|value| value.to_str()).unwrap();
            match read(&path, id) {
                Ok(incident) => incidents.push(Overview::from(&incident)),
                Err(_) => invalid.push(id.to_owned()),
            }
        }
        incidents.sort_by(|left, right| right.id.cmp(&left.id));
        Ok(Listing { incidents, invalid })
    }

    pub(crate) fn load(&self, id: &str) -> Result<Incident, &'static str> {
        let path = incident_path(&self.folder(), id, "json")?;
        let _guard = self
            .io
            .lock()
            .map_err(|_| "Incident storage unavailable.")?;
        read(&path, id)
    }

    pub(crate) fn save(&self, mut incident: Incident) -> Result<(), &'static str> {
        validate_final(&incident)?;
        incident.remove_user_text();
        let bytes = encode(&incident, Format::Json)?;
        let path = incident_path(&self.folder(), &incident.id, "json")?;
        let _guard = self
            .io
            .lock()
            .map_err(|_| "Incident storage unavailable.")?;
        let _writer = self.lock_writes()?;
        if path.is_file() {
            if read(&path, &incident.id).is_ok() {
                return Ok(());
            }
            return Err(
                "A damaged file already exists for this incident. Delete it before saving.",
            );
        }
        if self.files()?.len() >= STORE_LIMIT {
            return Err("Incident storage is full. Delete a saved incident first.");
        }
        atomic_write(&path, &bytes)
    }

    pub(crate) fn delete(&self, id: &str) -> Result<(), &'static str> {
        let path = incident_path(&self.folder(), id, "json")?;
        let _guard = self
            .io
            .lock()
            .map_err(|_| "Incident storage unavailable.")?;
        let _writer = self.lock_writes()?;
        fs::remove_file(path).map_err(|_| "Cannot delete the saved incident.")
    }

    pub(crate) fn export(
        &self,
        mut incident: Incident,
        format: Format,
    ) -> Result<Export, &'static str> {
        validate_final(&incident)?;
        incident.remove_user_text();
        if let Some(context) = &mut incident.external_radar_context {
            context.redact();
        }
        let bytes = encode(&incident, format)?;
        let path = incident_path(&self.root.join("exports"), &incident.id, format.extension())?;
        let _guard = self
            .io
            .lock()
            .map_err(|_| "Incident storage unavailable.")?;
        let _writer = self.lock_writes()?;
        if path.exists() {
            return if read_bounded(&path).is_ok_and(|existing| existing == bytes) {
                Ok(Export {
                    path: path.to_string_lossy().into_owned(),
                    bytes: bytes.len(),
                })
            } else {
                Err("An export with this name already exists. Move it before exporting again.")
            };
        }
        atomic_write(&path, &bytes)?;
        Ok(Export {
            path: path.to_string_lossy().into_owned(),
            bytes: bytes.len(),
        })
    }
}

fn valid_id(id: &str) -> bool {
    let mut parts = id.split('-');
    for length in [32, 8, 16] {
        if !parts.next().is_some_and(|part| {
            part.len() == length && part.bytes().all(|byte| byte.is_ascii_hexdigit())
        }) {
            return false;
        }
    }
    parts.next().is_none()
}

fn incident_path(folder: &Path, id: &str, extension: &str) -> Result<PathBuf, &'static str> {
    if !valid_id(id) {
        return Err("Invalid incident identifier.");
    }
    Ok(folder.join(format!("{id}.{extension}")))
}

fn read(path: &Path, id: &str) -> Result<Incident, &'static str> {
    let bytes = read_bounded(path)?;
    let mut incident: Incident =
        serde_json::from_slice(&bytes).map_err(|_| "Invalid incident JSON.")?;
    if incident.id != id {
        return Err("The incident identifier does not match its file.");
    }
    validate_final(&incident)?;
    incident.remove_user_text();
    Ok(incident)
}

fn read_bounded(path: &Path) -> Result<Vec<u8>, &'static str> {
    let file = File::open(path).map_err(|_| "Cannot open the incident.")?;
    if file
        .metadata()
        .map_err(|_| "Cannot read incident metadata.")?
        .len()
        > FILE_LIMIT
    {
        return Err("The incident exceeds the size limit.");
    }
    let mut bytes = Vec::new();
    file.take(FILE_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Cannot read the incident.")?;
    if bytes.len() as u64 > FILE_LIMIT {
        return Err("The incident exceeds the size limit.");
    }
    Ok(bytes)
}

fn validate_final(incident: &Incident) -> Result<(), &'static str> {
    if !matches!(
        (incident.schema_version, &incident.external_radar_context),
        (1, None) | (2, Some(_))
    ) || incident.trigger != "manual"
        || !matches!(incident.phase, Phase::Partial | Phase::Completed)
        || incident.history_ms > super::BEFORE
        || incident.followup_ms > super::AFTER
        || incident.finished.monotonic_ms < incident.marker.monotonic_ms
        || incident.rows.len() > super::CAPTURE_ROWS
        || incident.baseline.len() > super::SOURCES.len() * 2
    {
        return Err("The incident is incomplete, damaged, or uses an unsupported schema.");
    }
    Ok(())
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), &'static str> {
    fs::create_dir_all(path.parent().unwrap()).map_err(|_| "Cannot create the incident folder.")?;
    let temp = path.with_extension(format!(
        "{}.{}.tmp",
        path.extension().unwrap().to_string_lossy(),
        std::process::id()
    ));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .map_err(|_| "Cannot create a temporary incident file.")?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    let result = written.and_then(|()| fs::rename(&temp, path));
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result.map_err(|_| "Cannot write the incident file.")
}

fn encode(incident: &Incident, format: Format) -> Result<Vec<u8>, &'static str> {
    let bytes = match format {
        Format::Json => serde_json::to_vec(incident).map_err(|_| "Cannot encode incident JSON.")?,
        Format::Markdown => markdown(incident).into_bytes(),
        Format::Csv => csv(incident).into_bytes(),
    };
    if bytes.len() as u64 > FILE_LIMIT {
        return Err("The export exceeds the size limit.");
    }
    Ok(bytes)
}

pub(super) fn wire(value: impl Serialize) -> String {
    serde_json::to_value(value)
        .unwrap()
        .as_str()
        .unwrap()
        .to_owned()
}

fn optional(value: Option<u64>) -> String {
    value.map_or_else(String::new, |value| value.to_string())
}

fn offset(incident: &Incident, row: &Row) -> i128 {
    i128::from(row.time.monotonic_ms) - i128::from(incident.marker.monotonic_ms)
}

fn interface_rates(out: &mut String, incident: &Incident, interface: u32) {
    writeln!(out, "\n### Observed interface IF {interface}\n").unwrap();
    out.push_str("| Window | Direction | Samples | Median B/s | Peak B/s |\n| --- | --- | ---: | ---: | ---: |\n");
    for (window, before) in [("Before marker", true), ("After marker", false)] {
        for (direction, key) in [
            ("Download", "receiveBytesPerSecond"),
            ("Upload", "transmitBytesPerSecond"),
        ] {
            let mut rates: Vec<_> = incident
                .rows
                .iter()
                .filter(|row| {
                    row.category == Category::InterfaceMeasurement
                        && row.data["interface"].as_u64() == Some(u64::from(interface))
                        && (row.id < incident.marker_event_id) == before
                })
                .filter_map(|row| row.data["rates"][key].as_f64())
                .collect();
            rates.sort_unstable_by(f64::total_cmp);
            if let Some(peak) = rates.last() {
                let count = rates.len();
                let median = rates[(count - 1) / 2].midpoint(rates[count / 2]);
                writeln!(
                    out,
                    "| {window} | {direction} | {count} | {median:.1} | {peak:.1} |"
                )
                .unwrap();
            } else {
                writeln!(out, "| {window} | {direction} | 0 | N/A | N/A |").unwrap();
            }
        }
    }
    out.push_str("\nStatistics describe valid rate samples grouped by observation order. Full samples are available in JSON.\n");
}

fn timeline<'a>(out: &mut String, incident: &Incident, rows: impl Iterator<Item = &'a Row>) {
    out.push_str("| Record | Offset ms | Observed UTC ms | Source UTC ms | Source | Category | Evidence |\n| --- | ---: | ---: | ---: | --- | --- | --- |\n");
    for row in rows {
        let data = row
            .data
            .to_string()
            .replace('|', "&#124;")
            .replace('`', "&#96;");
        writeln!(
            out,
            "| #{} | {} | {} | {} | {} | {} | `{}` |",
            row.id,
            offset(incident, row),
            optional(row.time.observed_at_ms),
            optional(row.source_at_ms),
            wire(row.source),
            wire(row.category),
            data
        )
        .unwrap();
    }
}

fn markdown(incident: &Incident) -> String {
    let mut out = String::new();
    let completion = if incident
        .incomplete
        .iter()
        .any(|reason| reason == "system_sleep")
    {
        "Interrupted by Windows sleep"
    } else if incident
        .incomplete
        .iter()
        .any(|reason| reason == "stopped_early")
    {
        "Stopped early"
    } else {
        "Completed"
    };
    writeln!(out, "# NetScope network incident\n\n- ID: `{}`\n- NetScope: `{}`\n- Capture: {completion}\n- Result status: `{}`\n- Trigger: manual",
        incident.id, incident.netscope_version, wire(incident.phase)).unwrap();
    writeln!(out, "- Problem description: local user text omitted by the export privacy policy.\n- UTC Unix milliseconds at marker / finalization: {} / {}\n- Monotonic window: {} ms before, {} ms after",
        incident.marker.observed_at_ms.map_or_else(|| "unknown".into(), |value| value.to_string()),
        incident.finished.observed_at_ms.map_or_else(|| "unknown".into(), |value| value.to_string()),
        incident.history_ms, incident.followup_ms).unwrap();
    out.push_str("\n## Source availability at end\n\n");
    for (source, state) in &incident.sources {
        writeln!(out, "- `{}` — `{}`", wire(source), wire(state)).unwrap();
    }
    out.push_str("\n## Observations\n\n");
    if incident.observations.is_empty() {
        out.push_str("No supported observation was derived from the recorded evidence.\n");
    }
    for observation in &incident.observations {
        writeln!(
            out,
            "- `{}` ({}), evidence: {}{}",
            observation.category,
            observation.count,
            observation
                .evidence
                .iter()
                .map(|id| format!("#{id}"))
                .collect::<Vec<_>>()
                .join(", "),
            observation
                .detail
                .as_ref()
                .map_or(String::new(), |detail| format!(" — `{detail}`"))
        )
        .unwrap();
    }

    out.push_str("\n## Measurement coverage\n\n");
    for category in [Category::InterfaceMeasurement, Category::VpnCounters] {
        let count = incident
            .rows
            .iter()
            .filter(|row| row.category == category)
            .count();
        writeln!(out, "- `{}`: {count} records", wire(category)).unwrap();
    }
    if let Some(id) = incident.selected_interface {
        interface_rates(&mut out, incident, id);
    }
    if let Some(last) = incident
        .rows
        .iter()
        .rev()
        .find(|row| row.category == Category::VpnCounters)
    {
        writeln!(
            out,
            "- Last VPN/direct counters (record #{}): `{}`",
            last.id, last.data
        )
        .unwrap();
    }
    super::external_radar::write_markdown(&mut out, incident.external_radar_context.as_ref());

    if !incident.baseline.is_empty() {
        out.push_str("\n## Initial source context\n\n");
        timeline(&mut out, incident, incident.baseline.iter());
    }
    out.push_str("\n## Capture timeline\n\n");
    timeline(
        &mut out,
        incident,
        incident
            .rows
            .iter()
            .filter(|row| row.category != Category::InterfaceMeasurement),
    );
    let examples: std::collections::BTreeSet<_> = incident
        .observations
        .iter()
        .filter(|observation| observation.category == "interface_rate_decreased")
        .flat_map(|observation| observation.evidence.iter().copied())
        .collect();
    if !examples.is_empty() {
        out.push_str("\nInterface measurements referenced above:\n\n");
        for row in incident
            .rows
            .iter()
            .filter(|row| examples.contains(&row.id))
        {
            writeln!(
                out,
                "- #{} at {:+} ms — `{}`",
                row.id,
                offset(incident, row),
                row.data
            )
            .unwrap();
        }
    }
    out.push_str("\n## Limitations\n\n- Intervals and ordering use monotonic observation time. A blank source timestamp means the source did not supply one. Local logs are timestamped at observation.\n- Traffic rates are passively observed throughput. Source counters for VPN/direct have unverified units and scope.\n- Timing proximity alone cannot establish causation. Limited journal coverage and zero traffic do not establish a network fault.\n- System addresses and interface identifiers were removed. Timing and usage patterns can still be identifying.\n");
    for reason in &incident.incomplete {
        writeln!(out, "- Coverage flag: `{reason}`").unwrap();
    }
    out
}

fn csv_field(value: &str) -> String {
    if value.is_empty() {
        return String::new();
    }
    let potentially_formula = value.starts_with(['\t', '\r', '\n'])
        || value
            .trim_start()
            .starts_with(['=', '+', '-', '@', '＝', '＋', '－', '＠']);
    let prefix = if potentially_formula { "'" } else { "" };
    format!("\"{prefix}{}\"", value.replace('"', "\"\""))
}

fn csv(incident: &Incident) -> String {
    let mut out = String::from(
        "record_id,offset_ms,observed_utc_ms,source_utc_ms,source,category,interface,interval_ms,rx_total_bytes,tx_total_bytes,rx_bytes_per_second,tx_bytes_per_second,details_json,record_scope\r\n",
    );
    let context = incident.baseline.iter().map(|row| (row, "initial_context"));
    let capture = incident.rows.iter().map(|row| (row, "capture_window"));
    for (row, scope) in context.chain(capture) {
        let data = &row.data;
        let rates = &data["rates"];
        write!(
            out,
            "{},{},{},{},{},{},{},{},{},{},{},{},{},{}\r\n",
            row.id,
            offset(incident, row),
            optional(row.time.observed_at_ms),
            optional(row.source_at_ms),
            csv_field(&wire(row.source)),
            csv_field(&wire(row.category)),
            optional(data["interface"].as_u64()),
            data["intervalMs"]
                .as_f64()
                .map_or_else(String::new, |value| value.to_string()),
            csv_field(data["receive"]["bytes"].as_str().unwrap_or_default()),
            csv_field(data["transmit"]["bytes"].as_str().unwrap_or_default()),
            rates["receiveBytesPerSecond"]
                .as_f64()
                .map_or_else(String::new, |value| value.to_string()),
            rates["transmitBytesPerSecond"]
                .as_f64()
                .map_or_else(String::new, |value| value.to_string()),
            csv_field(&data.to_string()),
            scope
        )
        .unwrap();
    }
    let radar = serde_json::to_string(&incident.external_radar_context)
        .expect("typed Radar context is serializable");
    writeln!(
        out,
        ",,,,radar,external_radar_context,,,,,,,{},external_radar_context\r",
        csv_field(&radar),
    )
    .unwrap();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::incident::{
        Recorder, Source, Value,
        tests::{start, time},
    };

    fn incident() -> Incident {
        let mut recorder = Recorder::default();
        recorder.record(time(1), Source::Interfaces, Category::InterfaceMeasurement, None,
            serde_json::json!({"interface": 1, "receive": {"bytes": "9007199254740993"}, "rates": {"receiveBytesPerSecond": 2.5}}));
        start(&mut recorder, time(2));
        recorder.record(
            time(3),
            Source::VpnJournal,
            Category::DiagnosticError,
            Some(1_800_000_000_002),
            serde_json::json!({"kind": "connection_reset"}),
        );
        recorder.record(
            time(4),
            Source::LocalLogs,
            Category::DiagnosticError,
            None,
            Value::Null,
        );
        recorder.finish(time(10), true);
        recorder.recent.pop_front().unwrap()
    }

    #[test]
    fn json_round_trip_and_safe_exports() {
        let mut incident = incident();
        incident.remove_user_text();
        let json = encode(&incident, Format::Json).unwrap();
        let deserialized = serde_json::from_slice::<Incident>(&json).unwrap();
        assert_eq!(json, encode(&deserialized, Format::Json).unwrap());
        let md = markdown(&incident);
        assert!(md.contains("Problem description: local user text omitted"));
        assert!(md.contains("1800000000002"));
        assert!(md.contains("evidence: #3, #4"));
        let csv = csv(&incident);
        assert!(csv.contains("9007199254740993"));
        assert!(csv.contains(r#""{""kind"":""connection_reset""}""#));
        assert!(csv.contains("\r\n"));
        for export in [String::from_utf8(json).unwrap(), md, csv] {
            for private in ["Private title", "private.invalid", "do-not-save"] {
                assert!(!export.contains(private));
            }
        }
        assert_eq!(csv_field(" =1+2"), "\"' =1+2\"");
        assert_eq!(csv_field("@SUM(1,2)"), "\"'@SUM(1,2)\"");
        assert_eq!(csv_field("a,\"b\"\n"), "\"a,\"\"b\"\"\n\"");
    }

    #[test]
    fn reports_distinguish_initial_context_missing_rates_and_measured_zero() {
        let mut incident = incident();
        incident.selected_interface = Some(1);
        incident.baseline.push(Row {
            id: 0,
            time: time(0),
            source_at_ms: None,
            source: Source::Dns,
            category: Category::Snapshot,
            data: serde_json::json!({"adapterCount": 1}),
            bytes: 0,
        });
        let mut measurement = incident.rows[0].clone();
        measurement.id = 5;
        measurement.time = time(4);
        measurement.data["rates"]["receiveBytesPerSecond"] = serde_json::json!(0);
        incident.rows.push(measurement);

        let md = markdown(&incident);
        assert!(md.contains("| Before marker | Download | 1 | 2.5 | 2.5 |"));
        assert!(md.contains("| After marker | Download | 1 | 0.0 | 0.0 |"));
        assert!(md.contains("| After marker | Upload | 0 | N/A | N/A |"));
        let (context, capture) = md.split_once("## Capture timeline").unwrap();
        assert!(context.contains("## Initial source context"));
        assert!(context.contains("| #0 |"));
        assert!(!capture.contains("| #0 |"));
        assert!(capture.contains("| #2 |"));

        let csv = csv(&incident);
        let mut lines = csv.lines();
        assert!(lines.next().unwrap().ends_with(",record_scope"));
        assert!(lines.next().unwrap().ends_with(",initial_context"));
        assert!(
            lines
                .next_back()
                .unwrap()
                .ends_with(",external_radar_context")
        );
        assert!(lines.all(|row| row.ends_with(",capture_window")));
    }

    #[test]
    fn storage_is_explicit_bounded_and_handles_damaged_files() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let folder =
            std::env::temp_dir().join(format!("netscope-storage-{}-{unique}", std::process::id()));
        let store = Store::new(folder.clone());
        let incident = incident();
        let id = incident.id.clone();
        assert!(store.list().unwrap().incidents.is_empty());
        assert!(store.load("../outside").is_err());
        store.save(incident.clone()).unwrap();
        store.save(incident.clone()).unwrap();
        assert_eq!(store.list().unwrap().incidents.len(), 1);
        assert_eq!(store.load(&id).unwrap().description, None);
        let first = store.export(incident.clone(), Format::Json).unwrap();
        assert_eq!(
            store.export(incident, Format::Json).unwrap().bytes,
            first.bytes
        );
        let path = incident_path(&store.folder(), &id, "json").unwrap();
        fs::write(&path, "{broken").unwrap();
        assert!(store.load(&id).is_err());
        assert_eq!(
            store.list().unwrap().invalid.as_slice(),
            std::slice::from_ref(&id)
        );
        let oversized = File::create(&path).unwrap();
        oversized.set_len(FILE_LIMIT + 1).unwrap();
        drop(oversized);
        assert!(store.load(&id).is_err());
        store.delete(&id).unwrap();
        assert!(store.list().unwrap().invalid.is_empty());
        fs::remove_file(first.path).unwrap();
        fs::remove_dir(folder.join("exports")).unwrap();
        fs::remove_dir(folder.join("incidents")).unwrap();
        fs::remove_file(folder.join("incident.lock")).unwrap();
        fs::remove_dir(folder).unwrap();
    }

    #[test]
    fn radar_context_round_trips_and_all_exports_remove_location() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let folder = std::env::temp_dir().join(format!("netscope-radar-export-{unique}"));
        let store = Store::new(folder.clone());
        let demo = include_str!("../../../tests/fixtures/radar-incident.json");
        let mut input: Value = serde_json::from_str(demo).unwrap();
        let context = &mut input["externalRadarContext"];
        let snapshot = &mut context["snapshot"];
        snapshot["locationRedacted"] = false.into();
        snapshot["senderIp"] = "192.0.2.42".into();
        for scope in ["requestedScope", "returnedScope"] {
            snapshot[scope]["country"] = "ZZ".into();
            snapshot[scope]["region"] = "PRIVATE-REGION".into();
            snapshot[scope]["asn"] = 64512.into();
        }
        let incident: Incident = serde_json::from_value(input).unwrap();
        let id = incident.id.clone();
        store.save(incident).unwrap();
        let local = store.load(&id).unwrap();
        let local_json = serde_json::to_value(&local).unwrap();
        for scope in ["requestedScope", "returnedScope"] {
            assert_eq!(
                local_json["externalRadarContext"]["snapshot"][scope]["asn"],
                64512
            );
        }
        assert!(!local_json.to_string().contains("192.0.2.42"));

        let mut outputs = Vec::new();
        for format in [Format::Json, Format::Markdown, Format::Csv] {
            let export = store.export(local.clone(), format).unwrap();
            let content = fs::read_to_string(&export.path).unwrap();
            for private in ["ZZ", "PRIVATE-REGION", "64512", "192.0.2.42", "senderIp"] {
                assert!(!content.contains(private));
            }
            outputs.push(content);
            fs::remove_file(&export.path).unwrap();
        }
        let exported: Value = serde_json::from_str(&outputs[0]).unwrap();
        let demo: Incident = serde_json::from_str(demo).unwrap();
        assert_eq!(exported, serde_json::to_value(demo).unwrap());
        assert!(outputs[1].contains("## External Radar Context"));
        assert!(outputs[1].contains("87.5 success (%)"));
        assert!(outputs[1].contains("unconfirmed aggregation window, scope and threshold"));
        let csv_radar = outputs[2].lines().last().unwrap();
        let csv_context = csv_radar
            .strip_prefix(",,,,radar,external_radar_context,,,,,,,\"")
            .unwrap()
            .strip_suffix("\",external_radar_context")
            .unwrap()
            .replace("\"\"", "\"");
        assert_eq!(
            serde_json::from_str::<Value>(&csv_context).unwrap(),
            exported["externalRadarContext"],
        );

        store.delete(&id).unwrap();
        let path = incident_path(&store.folder(), &id, "json").unwrap();
        let mut legacy = exported.clone();
        legacy["schemaVersion"] = 1.into();
        legacy
            .as_object_mut()
            .unwrap()
            .remove("externalRadarContext");
        for version in ["0.1.0-alpha.6", "0.1.0-alpha.7"] {
            legacy["netscopeVersion"] = version.into();
            fs::write(&path, serde_json::to_vec(&legacy).unwrap()).unwrap();
            let loaded = store.load(&id).unwrap();
            assert!(loaded.external_radar_context.is_none());
            assert_eq!(loaded.netscope_version, version);
            assert!(markdown(&loaded).contains("unavailable in this incident schema"));
            assert!(csv(&loaded).ends_with("\"null\",external_radar_context\r\n"));
        }
        store.delete(&id).unwrap();
        fs::remove_dir(folder.join("exports")).unwrap();
        fs::remove_dir(folder.join("incidents")).unwrap();
        fs::remove_file(folder.join("incident.lock")).unwrap();
        fs::remove_dir(folder).unwrap();
    }

    #[test]
    fn view_only_radar_never_adds_snapshot_data_to_incident() {
        let mut incident = incident();
        incident.external_radar_context = Some(super::super::external_radar::Context::capture(
            super::super::IncidentCache::ViewOnly,
            incident.marker,
            incident.history_ms,
        ));
        let replay: Incident =
            serde_json::from_slice(&encode(&incident, Format::Json).unwrap()).unwrap();
        assert_eq!(
            serde_json::to_value(replay).unwrap()["externalRadarContext"],
            serde_json::json!({"status": "view_only"}),
        );
    }
}
