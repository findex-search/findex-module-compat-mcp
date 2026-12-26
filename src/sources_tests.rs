use findex_proto::v1::property_value::Kind;
use findex_proto::v1::{
    Availability, PropertyValue, SourceDevice, SourceDisk, SourceVolume, SourcesResponse,
};
use serde_json::{Value, json};

use super::{LIST, MAX_PROPERTIES, PROPERTIES, call, time};

const HOUR: i64 = 3600 * 1_000_000_000;
const NOW: i64 = 500_000 * HOUR;

fn volume(id: &str, root: &str, props: Vec<(&str, Kind)>) -> SourceVolume {
    SourceVolume {
        volume_id: id.into(),
        index_roots: vec![root.into()],
        properties_reported_ns: Some(NOW - 30 * HOUR),
        properties: props
            .into_iter()
            .map(|(k, v)| (k.to_owned(), PropertyValue { kind: Some(v) }))
            .collect(),
        ..SourceVolume::default()
    }
}

fn text(s: &str) -> Kind {
    Kind::Text(s.into())
}

fn disk(id: &str, volumes: &[&str], props: Vec<(&str, Kind)>) -> SourceDisk {
    SourceDisk {
        disk_id: id.into(),
        volume_ids: volumes.iter().map(|v| (*v).to_owned()).collect(),
        reported_ns: NOW - 2 * HOUR,
        properties: volume("", "", props).properties,
    }
}

fn sources() -> SourcesResponse {
    let nas = SourceDevice {
        device_id: "1".into(),
        name: "nas".into(),
        availability: Availability::Online.into(),
        state: "online".into(),
        volumes: vec![
            volume(
                "7",
                "/mnt/pool",
                vec![("fs.uuid", text("u")), ("smart.passed", Kind::Flag(true))],
            ),
            volume("8", "/mnt/bare/", vec![]),
        ],
        disks: vec![
            disk(
                "A",
                &["7"],
                vec![
                    ("smart.005_reallocated_sector_ct.raw", Kind::Int(0)),
                    ("smart.passed", Kind::Flag(true)),
                    ("smart.read_at", Kind::TimeNs(NOW - 9 * HOUR)),
                ],
            ),
            disk("B", &["7"], vec![("smart.passed", Kind::Flag(false))]),
            disk("PARITY", &[], vec![("smart.unavailable", text("standby"))]),
        ],
        ..SourceDevice::default()
    };
    let old_pc = SourceDevice {
        device_id: "2".into(),
        name: "PC".into(),
        state: "offline".into(),
        volumes: ["1", "2"]
            .map(|id| {
                let props = vec![
                    ("disk.serial", text("S")),
                    ("fs.uuid", text("u")),
                    ("smart.passed", Kind::Flag(true)),
                ];
                volume(id, "C:", props)
            })
            .into(),
        ..SourceDevice::default()
    };
    SourcesResponse {
        server_time_ns: NOW,
        devices: vec![nas, old_pc],
    }
}

fn run(tool: &str, args: &Value) -> Value {
    let r = call(tool, args, Ok(sources()));
    assert_eq!(r["isError"], false, "{r}");
    r["structuredContent"].clone()
}

#[test]
fn overview_tells_missing_smart_from_passed_and_shows_its_age() {
    let r = run(LIST, &json!({}));
    let nas = &r["devices"][0];
    assert_eq!(nas["disks_complete"], true);
    assert_eq!(nas["volumes"][0]["age_seconds"], 30 * 3600);
    let smart = |i: usize| &nas["disks"][i]["smart"];
    assert_eq!(smart(0)["status"], "passed");
    assert_eq!(
        smart(0)["age_seconds"],
        9 * 3600,
        "read before it fell asleep"
    );
    assert_eq!(smart(1)["status"], "failed");
    assert_eq!(smart(1)["age_seconds"], 2 * 3600);
    assert_eq!(
        smart(2),
        &json!({ "status": "not_reported", "reason": "standby" })
    );
}

#[test]
fn agents_without_a_disk_list_fall_back_to_the_disks_under_volumes() {
    let r = run(LIST, &json!({ "device": "pc" }));
    let pc = &r["devices"][0];
    assert_eq!(pc["disks_complete"], false);
    assert_eq!(pc["disks"].as_array().map(Vec::len), Some(1));
    assert_eq!(pc["disks"][0]["volume_ids"], json!(["1", "2"]));
    assert_eq!(pc["disks"][0]["age_seconds"], 30 * 3600);
}

#[test]
fn filters_by_device_volume_and_disk() {
    let r = run(LIST, &json!({ "volume": "/mnt/pool" }));
    assert_eq!(r["devices"].as_array().map(Vec::len), Some(1));
    assert_eq!(r["devices"][0]["disks"].as_array().map(Vec::len), Some(2));
    let r = run(PROPERTIES, &json!({ "volume": "7" }));
    assert_eq!(r["volumes"][0]["properties"], json!({ "fs.uuid": "u" }));
    let r = run(PROPERTIES, &json!({ "disk": "a", "keys": ["smart.0"] }));
    assert_eq!(r["volumes"], json!([]));
    assert_eq!(
        r["disks"][0]["properties"],
        json!({ "smart.005_reallocated_sector_ct.raw": 0 })
    );
    for bad in [
        json!({ "device": "nope" }),
        json!({ "volume": 7 }),
        json!({ "disk": "nope" }),
        json!({ "keys": "smart." }),
    ] {
        let r = call(PROPERTIES, &bad, Ok(sources()));
        assert_eq!(r["isError"], true, "{bad}");
    }
    assert_eq!(call(LIST, &json!({}), Err("x".into()))["isError"], true);
}

#[test]
fn long_property_lists_are_cut_and_say_so() {
    let mut s = sources();
    s.devices[0].volumes[1].properties = (0..MAX_PROPERTIES + 5)
        .map(|i| {
            let one = PropertyValue {
                kind: Some(Kind::Int(1)),
            };
            (format!("x.{i}"), one)
        })
        .collect();
    let r = call(PROPERTIES, &json!({ "volume": "8" }), Ok(s));
    assert_eq!(r["structuredContent"]["omitted"], 5);
}

#[test]
fn times_are_rfc_3339() {
    assert_eq!(time(0), "1970-01-01T00:00:00Z");
    assert_eq!(time(951_827_696_000_000_000), "2000-02-29T12:34:56Z");
    assert_eq!(time(1_798_761_599_000_000_000), "2026-12-31T23:59:59Z");
}
