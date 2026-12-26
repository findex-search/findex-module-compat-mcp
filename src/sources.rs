//! The Source tools: `list_sources` (a compact overview of Devices, Volumes and Disks) and
//! `get_source_properties` (their raw properties, filtered by key prefix).

use std::borrow::Cow;
use std::fmt::Write as _;

use findex_proto::v1::property_value::Kind;
use findex_proto::v1::{
    Availability, PropertyValue, SourceDevice, SourceDisk, SourceVolume, SourcesResponse,
};
use serde_json::{Map, Value, json};

pub(crate) const LIST: &str = "list_sources";
pub(crate) const PROPERTIES: &str = "get_source_properties";

/// Most properties one `get_source_properties` reply carries; a NAS with SMART data on every disk
/// has thousands.
const MAX_PROPERTIES: usize = 1000;

type Properties = std::collections::BTreeMap<String, PropertyValue>;

pub(crate) fn definitions() -> [Value; 2] {
    let device =
        json!({ "type": "string", "description": "Only this device: its name or device_id" });
    let volume = json!({ "type": "string", "description": "Only this volume (and the disks under it): its volume_id, an index root, or its name" });
    let annotations = json!({ "readOnlyHint": true, "openWorldHint": false });
    [
        json!({
            "name": LIST,
            "title": "List devices, volumes and disks",
            "description": "List the user's devices (online state, agent version, last contact), their volumes \
                (space, filesystem, sync state, number of indexed entries) and their physical disks (model, \
                serial, temperature, SMART verdict). smart.status is 'passed', 'failed' or 'not_reported', which \
                never means healthy; smart.reason says why when known. Facts are as old as reported_at / \
                age_seconds, also on an online device; smart.read_at is older still when the disk was asleep. \
                With disks_complete false, disks without an indexed volume are missing. Use \
                get_source_properties for SMART attributes and everything else.",
            "inputSchema": {
                "type": "object",
                "properties": { "device": device, "volume": volume },
                "additionalProperties": false
            },
            "annotations": annotations
        }),
        json!({
            "name": PROPERTIES,
            "title": "Get volume and disk properties",
            "description": "All raw properties of volumes (partition.*, fs.*) and of \
                physical disks (disk.*, smart.*, nvme.*), plus any other key an agent reports. Units are in the \
                key (_bytes, _c, _hours, _pct); keys ending in _at are Unix nanoseconds. Narrow it with device, \
                volume, disk and keys.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "device": device,
                    "volume": volume,
                    "disk": { "type": "string", "description": "Only this disk: its disk_id from list_sources. Leaves volumes out" },
                    "keys": {
                        "type": "array", "items": { "type": "string" },
                        "description": "Only keys starting with one of these, such as [\"smart.\", \"nvme.\"]"
                    }
                },
                "additionalProperties": false
            },
            "annotations": annotations
        }),
    ]
}

fn failure(text: &str) -> Value {
    json!({ "content": [{ "type": "text", "text": text }], "isError": true })
}

/// A Device with the Volumes and Disks the caller asked for.
struct Picked<'a> {
    device: &'a SourceDevice,
    volumes: Vec<&'a SourceVolume>,
    disks: Vec<Cow<'a, SourceDisk>>,
}

/// Runs a Source tool.
pub(crate) fn call(tool: &str, args: &Value, sources: Result<SourcesResponse, String>) -> Value {
    let reply = match sources {
        Ok(r) => r,
        Err(e) => return failure(&format!("listing sources failed: {e}")),
    };
    // A filter of the wrong type must not silently widen the answer to everything.
    for name in ["device", "volume", "disk"] {
        if !matches!(args[name], Value::Null | Value::String(_)) {
            return failure(&format!("{name} must be a string"));
        }
    }
    let [device, volume, disk] = ["device", "volume", "disk"].map(|n| args[n].as_str());
    let picked: Vec<Picked<'_>> = reply
        .devices
        .iter()
        .filter(|d| device.is_none_or(|want| d.device_id == want || same(&d.name, want)))
        .map(|d| pick(d, volume, disk))
        .filter(|p| {
            (volume.is_none() || !p.volumes.is_empty()) && (disk.is_none() || !p.disks.is_empty())
        })
        .collect();
    if picked.is_empty() && (device.is_some() || volume.is_some() || disk.is_some()) {
        return failure("no device, volume or disk matches; call list_sources without arguments");
    }
    if tool == LIST {
        return list(&picked, reply.server_time_ns);
    }
    match key_prefixes(&args["keys"]) {
        Ok(keys) => properties(&picked, &keys, disk.is_none(), reply.server_time_ns),
        Err(e) => failure(e),
    }
}

fn pick<'a>(d: &'a SourceDevice, volume: Option<&str>, disk: Option<&str>) -> Picked<'a> {
    let volumes: Vec<&SourceVolume> = d
        .volumes
        .iter()
        .filter(|v| volume.is_none_or(|want| volume_is(v, want)))
        .collect();
    let mut disks = disks(d);
    if volume.is_some() {
        disks.retain(|k| volumes.iter().any(|v| k.volume_ids.contains(&v.volume_id)));
    }
    disks.retain(|k| disk.is_none_or(|want| same(&k.disk_id, want)));
    Picked {
        device: d,
        volumes,
        disks,
    }
}

/// The Device's Disks. An Agent that doesn't report them yet still has the disk under each
/// Volume among the Volume Properties: then those, one per serial number.
fn disks(d: &SourceDevice) -> Vec<Cow<'_, SourceDisk>> {
    if !d.disks.is_empty() {
        return d.disks.iter().map(Cow::Borrowed).collect();
    }
    let mut out: Vec<SourceDisk> = Vec::new();
    for v in &d.volumes {
        let properties: Properties = v
            .properties
            .iter()
            .filter(|(k, _)| is_disk_key(k))
            .map(|(k, p)| (k.clone(), p.clone()))
            .collect();
        // Without a time there's no telling how old the facts are: leave the disk out.
        let (false, Some(reported_ns)) = (properties.is_empty(), v.properties_reported_ns) else {
            continue;
        };
        let disk_id = match properties.get("disk.serial").map(value) {
            Some(Value::String(serial)) => serial,
            _ => format!("volume:{}", v.volume_id),
        };
        if let Some(known) = out.iter_mut().find(|k| k.disk_id == disk_id) {
            known.volume_ids.push(v.volume_id.clone());
        } else {
            out.push(SourceDisk {
                disk_id,
                volume_ids: vec![v.volume_id.clone()],
                reported_ns,
                properties,
            });
        }
    }
    out.into_iter().map(Cow::Owned).collect()
}

fn key_prefixes(v: &Value) -> Result<Vec<&str>, &'static str> {
    const WRONG: &str = "keys must be a list of key prefixes";
    match v {
        Value::Null => Ok(Vec::new()),
        Value::Array(a) => a.iter().map(|k| k.as_str().ok_or(WRONG)).collect(),
        _ => Err(WRONG),
    }
}

fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

fn volume_is(v: &SourceVolume, want: &str) -> bool {
    let trim = |s: &str| s.trim_end_matches(['/', '\\']).to_owned();
    v.volume_id == want
        || same(&display_name(v), want)
        || v.index_roots.iter().any(|r| same(&trim(r), &trim(want)))
}

/// The Volume's name as clients show it: set by the Agent, else its Index Root.
fn display_name(v: &SourceVolume) -> String {
    match v.properties.get("volume.display_name").map(value) {
        Some(Value::String(name)) => name,
        _ => v
            .index_roots
            .first()
            .unwrap_or(&v.mount_point)
            .trim_start_matches(r"\\?\")
            .to_owned(),
    }
}

/// A property's raw value.
fn value(p: &PropertyValue) -> Value {
    match &p.kind {
        Some(Kind::Int(i) | Kind::TimeNs(i)) => json!(i),
        Some(Kind::Float(f)) => json!(f),
        Some(Kind::Text(t)) => json!(t),
        Some(Kind::Flag(b)) => json!(b),
        None => Value::Null,
    }
}

/// Unix ns as RFC 3339 UTC, to the second.
fn time(ns: i64) -> String {
    let secs = ns.div_euclid(1_000_000_000);
    let (days, s) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Civil date from days since 1970-01-01 (Howard Hinnant's method).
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
        s / 3600,
        s / 60 % 60,
        s % 60
    )
}

/// Whole seconds from `then` to `now`.
fn age(then: i64, now: i64) -> i64 {
    now.saturating_sub(then).max(0) / 1_000_000_000
}

fn disk(k: &SourceDisk, now: i64) -> Value {
    let get = |key: &str| k.properties.get(key).map(value);
    let status = match get("smart.passed") {
        Some(Value::Bool(true)) => "passed",
        Some(Value::Bool(false)) => "failed",
        _ => "not_reported",
    };
    let mut smart = json!({ "status": status });
    // Counters without a verdict still have a reading time; no data at all has a reason.
    if let Some(reason) = get("smart.unavailable") {
        smart["reason"] = reason;
    } else if k
        .properties
        .keys()
        .any(|k| k.starts_with("smart.") || k.starts_with("nvme."))
    {
        let read = get("smart.read_at")
            .and_then(|v| v.as_i64())
            .unwrap_or(k.reported_ns);
        smart["read_at"] = json!(time(read));
        smart["age_seconds"] = json!(age(read, now));
    }
    json!({
        "disk_id": k.disk_id,
        "device_path": get("disk.device"),
        "slot": get("disk.unraid_slot"),
        "volume_ids": k.volume_ids,
        "model": get("disk.model"),
        "serial": get("disk.serial"),
        "size_bytes": get("disk.size_bytes"),
        "asleep": get("disk.asleep"),
        "temperature_c": get("disk.temperature_c"),
        "smart": smart,
        "reported_at": time(k.reported_ns),
        "age_seconds": age(k.reported_ns, now),
    })
}

fn list(picked: &[Picked<'_>], now: i64) -> Value {
    let mut text = format!("{} devices", picked.len());
    let devices: Vec<Value> = picked
        .iter()
        .map(|p| {
            let d = p.device;
            let _ = write!(text, "\n{}: {}", d.name, d.state);
            if let Some(t) = d.last_seen_ns {
                let _ = write!(text, ", last seen {}", time(t));
            }
            let volumes: Vec<Value> = p.volumes.iter().map(|v| volume(v, now)).collect();
            let disks: Vec<Value> = p.disks.iter().map(|k| disk(k, now)).collect();
            for v in &volumes {
                let _ = write!(text, "\n  {}", volume_line(v));
            }
            for k in &disks {
                let _ = write!(text, "\n  {}", disk_line(k));
            }
            json!({
                "device_id": d.device_id,
                "name": d.name,
                "owner": d.owner,
                "platform": known(&d.platform),
                "agent_version": known(&d.agent_version),
                "online": d.availability() == Availability::Online,
                "state": d.state,
                "revoked": d.revoked,
                "enrolled_at": time(d.created_ns),
                "last_seen_at": d.last_seen_ns.map(time),
                "volumes": volumes,
                "disks": disks,
                "disks_complete": !d.disks.is_empty(),
            })
        })
        .collect();
    json!({
        "content": [{ "type": "text", "text": text }],
        "structuredContent": { "server_time": time(now), "devices": devices },
        "isError": false,
    })
}

/// `None` for the protobuf default of a text the Server doesn't have.
fn known(s: &str) -> Option<&str> {
    (!s.is_empty()).then_some(s)
}

fn volume(v: &SourceVolume, now: i64) -> Value {
    let get = |key: &str| v.properties.get(key).map(value);
    json!({
        "volume_id": v.volume_id,
        "name": display_name(v),
        "index_roots": v.index_roots,
        "mount_point": v.mount_point,
        "volume_path": known(&v.volume_path),
        "filesystem": known(&v.filesystem),
        "label": get("partition.label"),
        "total_bytes": get("partition.total_bytes"),
        "free_bytes": get("partition.free_bytes"),
        "hidden": v.hidden,
        "capabilities": v.capabilities,
        "access_tier": known(&v.access_tier),
        "entries": v.entries,
        "folders": v.folders,
        "files_bytes": v.size_bytes,
        "last_synced_at": v.last_synced_ns.map(time),
        "reconciling": v.reconciling,
        "reported_at": v.properties_reported_ns.map(time),
        "age_seconds": v.properties_reported_ns.map(|t| age(t, now)),
        "property_count": v.properties.len(),
    })
}

fn volume_line(v: &Value) -> String {
    let mut line = format!(
        "volume {} [{}]",
        v["name"].as_str().unwrap_or_default(),
        v["volume_id"].as_str().unwrap_or_default()
    );
    if let (Some(free), Some(total)) = (v["free_bytes"].as_u64(), v["total_bytes"].as_u64()) {
        let _ = write!(line, ", {free} of {total} bytes free");
    }
    line + &reported(v)
}

fn disk_line(k: &Value) -> String {
    let mut line = format!(
        "disk {} ({}), SMART {}",
        k["disk_id"].as_str().unwrap_or_default(),
        k["model"].as_str().unwrap_or("unknown model"),
        k["smart"]["status"].as_str().unwrap_or_default()
    );
    if let Some(reason) = k["smart"]["reason"].as_str() {
        let _ = write!(line, " ({reason})");
    }
    if let Some(t) = k["smart"]["read_at"].as_str() {
        let _ = write!(line, " read {t}");
    }
    line + &reported(k)
}

fn reported(v: &Value) -> String {
    match v["reported_at"].as_str() {
        Some(t) => format!(", reported {t}"),
        None => ", report time unknown".to_owned(),
    }
}

/// The Volume's properties, without those of the disk under it when the Device lists its Disks:
/// they'd be in the reply twice.
fn own_properties<'a>(d: &SourceDevice, v: &'a SourceVolume) -> Cow<'a, Properties> {
    if d.disks.is_empty() {
        return Cow::Borrowed(&v.properties);
    }
    let own = v.properties.iter().filter(|(k, _)| !is_disk_key(k));
    Cow::Owned(own.map(|(k, p)| (k.clone(), p.clone())).collect())
}

fn is_disk_key(key: &str) -> bool {
    ["disk.", "smart.", "nvme."]
        .iter()
        .any(|p| key.starts_with(p))
}

/// Collects properties up to [`MAX_PROPERTIES`] over the whole reply.
struct Budget<'a> {
    prefixes: &'a [&'a str],
    shown: usize,
    omitted: usize,
    text: String,
}

impl Budget<'_> {
    fn take(&mut self, title: &str, all: &Properties) -> Map<String, Value> {
        let _ = writeln!(self.text, "{title}");
        let mut out = Map::new();
        for (key, p) in all {
            if !self.prefixes.is_empty() && !self.prefixes.iter().any(|x| key.starts_with(x)) {
                continue;
            }
            if self.shown == MAX_PROPERTIES {
                self.omitted += 1;
                continue;
            }
            self.shown += 1;
            let raw = value(p);
            let _ = writeln!(self.text, "  {key} = {raw}");
            out.insert(key.clone(), raw);
        }
        out
    }
}

fn properties(picked: &[Picked<'_>], prefixes: &[&str], with_volumes: bool, now: i64) -> Value {
    let mut budget = Budget {
        prefixes,
        shown: 0,
        omitted: 0,
        text: String::new(),
    };
    let (mut volumes, mut disks) = (Vec::new(), Vec::new());
    for p in picked {
        let d = p.device;
        for k in &p.disks {
            let at = time(k.reported_ns);
            let title = format!("{} disk {}, reported {at}", d.name, k.disk_id);
            disks.push(json!({
                "device": d.name,
                "disk_id": k.disk_id,
                "volume_ids": k.volume_ids,
                "reported_at": at,
                "age_seconds": age(k.reported_ns, now),
                "properties": budget.take(&title, &k.properties),
            }));
        }
        for v in p.volumes.iter().filter(|_| with_volumes) {
            let at = v.properties_reported_ns.map(time);
            let title = format!(
                "{} volume {} [{}], reported {}",
                d.name,
                display_name(v),
                v.volume_id,
                at.as_deref().unwrap_or("at an unknown time")
            );
            volumes.push(json!({
                "device": d.name,
                "volume_id": v.volume_id,
                "name": display_name(v),
                "reported_at": at,
                "age_seconds": v.properties_reported_ns.map(|t| age(t, now)),
                "properties": budget.take(&title, &own_properties(d, v)),
            }));
        }
    }
    let Budget {
        omitted, mut text, ..
    } = budget;
    if omitted > 0 {
        let _ = writeln!(
            text,
            "{omitted} more properties left out: narrow it with device, volume, disk or keys"
        );
    }
    json!({
        "content": [{ "type": "text", "text": text }],
        "structuredContent": {
            "server_time": time(now), "disks": disks, "volumes": volumes, "omitted": omitted
        },
        "isError": false,
    })
}

#[cfg(test)]
#[path = "sources_tests.rs"]
mod tests;
