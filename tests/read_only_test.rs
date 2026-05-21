use std::fs;

use minga::{MingaClient, MingaConfig};
use prost::Message;

const UUID: &str = "6fc30a09-586c-4fa2-908d-d5566ff99d48";

fn get_refresh_token() -> String {
    fs::read_to_string("/tmp/minga_refresh")
        .expect("missing /tmp/minga_refresh")
        .trim()
        .to_string()
}

fn get_client() -> MingaClient {
    let mut cfg = MingaConfig::new("https://api.us.minga.io");
    if let Ok(content) = fs::read_to_string("/tmp/minga_cookies") {
        let tmp = std::env::temp_dir().join("minga_cookies_export.txt");
        fs::write(&tmp, content.trim()).ok();
        cfg = cfg.with_cookies(tmp.to_string_lossy().to_string());
    }
    let client = MingaClient::from_config(&cfg);
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(client.login_with_refresh_token(&get_refresh_token()))
        .expect("login_with_refresh_token failed");
    client
}

fn grpc_call_raw(client: &MingaClient, service: &str, method: &str, body: &[u8]) -> Vec<u8> {
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(client.call(service, method, body)).unwrap()
}

fn decode<T: prost::Message + Default>(bytes: &[u8]) -> T {
    T::decode(bytes).unwrap()
}

fn eprintln_hex(label: &str, bytes: &[u8]) {
    let max = bytes.len().min(64);
    let hex: Vec<String> = bytes[..max].iter().map(|b| format!("{b:02x}")).collect();
    eprintln!("  {label}: {} bytes [{}{}]", bytes.len(), hex.join(" "),
        if bytes.len() > 64 { "..." } else { "" });
}

fn uuid_payload() -> Vec<u8> {
    let mut body = Vec::new();
    body.push(0x0a);
    body.push(UUID.len() as u8);
    body.extend_from_slice(UUID.as_bytes());
    body
}

fn uuid_with_flag() -> Vec<u8> {
    let mut body = uuid_payload();
    body.push(0x10);
    body.push(0x01);
    body
}

// ── LoginManager ──────────────────────────────────────────────────────

#[test]
fn test_validate() {
    let client = get_client();
    let data = grpc_call_raw(&client, "LoginManager", "Validate", &[]);
    let resp: minga::LoginValidationResponse = decode(&data);
    assert!(!resp.custom_auth_token.is_empty());
    eprintln!("Validate: custom_auth_token={}", resp.custom_auth_token);
}

#[test]
fn test_on_startup() {
    let client = get_client();
    let data = grpc_call_raw(&client, "LoginManager", "OnStartup", &[]);
    eprintln_hex("OnStartup", &data);
    eprintln!("OnStartup: {} bytes total", data.len());
}

// ── PeopleManager ──────────────────────────────────────────────────────

#[test]
fn test_read_people_self() {
    let client = get_client();
    let data = grpc_call_raw(&client, "PeopleManager", "readPeople", &uuid_with_flag());
    let resp: minga::ReadPeopleResponse = decode(&data);
    eprintln!("readPeople: {} persons", resp.person_list.len());
    for p in &resp.person_list {
        let name = p.identity.as_ref()
            .map(|i| format!("{} {}", i.first_name, i.last_name))
            .unwrap_or_default();
        eprintln!("  {} | role={} | active={} | archived={} | asb={}",
            name, p.account_role_type, p.active, p.archived, p.asb_member);
        if let Some(id) = &p.identity {
            eprintln!("    email={}", id.email_address);
        }
    }
}

// ── ProfileService ────────────────────────────────────────────────────

#[test]
fn test_read_profile() {
    let client = get_client();
    // Try with person_hash (field 1 = string UUID)
    let mut body = Vec::new();
    body.push(0x0a);
    body.push(UUID.len() as u8);
    body.extend_from_slice(UUID.as_bytes());
    let data = grpc_call_raw(
        &client, "ProfileService", "readProfile", &body,
    );
    eprintln!("Profile: {} bytes (raw)", data.len());
    eprintln_hex("raw", &data);
    // Proto decode fails because the server response has mismatched wire types
    // vs our PersonViewMinimal definition. Print raw fields instead.
}

// ── MingaManager ───────────────────────────────────────────────────────

#[test]
fn test_get_stats_for_student() {
    let client = get_client();
    let data = grpc_call_raw(
        &client, "MingaManager", "GetStatsForStudent", &uuid_with_flag(),
    );
    eprintln_hex("GetStatsForStudent", &data);
    eprintln!("GetStatsForStudent: {} bytes", data.len());
}

// ── MembershipListManager ──────────────────────────────────────────────

#[test]
fn test_get_memberships_for_person() {
    let client = get_client();
    // HAR shows: field 2 = repeated string ["STICKER", "NO_ACCESS"], field 3 = string UUID
    let mut body = Vec::new();
    // field 2: "STICKER"
    body.extend_from_slice(&[0x12, 0x07]);
    body.extend_from_slice(b"STICKER");
    // field 2: "NO_ACCESS"
    body.extend_from_slice(&[0x12, 0x09]);
    body.extend_from_slice(b"NO_ACCESS");
    // field 3: UUID
    body.push(0x1a);
    body.push(UUID.len() as u8);
    body.extend_from_slice(UUID.as_bytes());
    let data = grpc_call_raw(
        &client,
        "membership_list.MembershipListManager",
        "GetMembershipsForPerson",
        &body,
    );
    eprintln_hex("MembershipsForPerson", &data);
    eprintln!("MembershipsForPerson: {} bytes", data.len());
}

// ── HallPassManager ────────────────────────────────────────────────────

#[test]
fn test_get_hall_passes() {
    let client = get_client();
    let data = grpc_call_raw(
        &client,
        "minga.hall_pass.HallPassManager",
        "GetHallPassesForRecipient",
        &uuid_payload(),
    );
    eprintln_hex("HallPassesForRecipient", &data);
    eprintln!("HallPassesForRecipient: {} bytes", data.len());
}

// ── StudentScheduleManager ─────────────────────────────────────────────

#[test]
fn test_get_student_schedule() {
    let client = get_client();
    // HAR showed just UUID in field 1 — timestamps are optional
    let data = grpc_call_raw(
        &client,
        "minga.student_schedule.StudentScheduleManager",
        "GetStudentScheduleForRecipient",
        &uuid_payload(),
    );
    eprintln_hex("Schedule", &data);
    eprintln!("Schedule: {} bytes", data.len());
}

// ── RegistrationManager ────────────────────────────────────────────────

#[test]
fn test_get_registrations() {
    let client = get_client();
    // Exact payload from HAR: two identical date-range submessages (2026-05-20 + field4),
    // then "flex", then UUID
    // Submessage: Date(year=2026, month=5, day=20) + field4=45074
    let submsg: &[u8] = &[0x08, 0xea, 0x0f, 0x10, 0x05, 0x18, 0x14, 0x20, 0x92, 0xe0, 0x02];
    let mut body = Vec::new();
    // field 1: submessage
    body.push(0x0a); body.push(submsg.len() as u8); body.extend_from_slice(submsg);
    // field 2: identical submessage
    body.push(0x12); body.push(submsg.len() as u8); body.extend_from_slice(submsg);
    // field 3: string "flex"
    body.extend_from_slice(&[0x1a, 0x04]);
    body.extend_from_slice(b"flex");
    // field 4: string UUID
    body.push(0x22);
    body.push(UUID.len() as u8);
    body.extend_from_slice(UUID.as_bytes());
    let data = grpc_call_raw(
        &client,
        "registration.RegistrationManager",
        "GetMyRegistrations",
        &body,
    );
    eprintln_hex("Registrations", &data);
    eprintln!("Registrations: {} bytes", data.len());
}

// ── PbisManager ────────────────────────────────────────────────────────

#[test]
fn test_get_pbis_tools_behaviors() {
    let client = get_client();
    let data = grpc_call_raw(
        &client,
        "minga.pbis.PbisManager",
        "GetStudentToolsBehaviors",
        &[],
    );
    eprintln_hex("PBIS", &data);
    eprintln!("PBIS: {} bytes", data.len());
}



// ── ClassTypesService ──────────────────────────────────────────────────

#[test]
fn test_class_types() {
    let client = get_client();
    let req = minga::GetClassTypesRequest {};
    let data = grpc_call_raw(
        &client, "ClassTypesService", "GetClassTypes",
        &prost::Message::encode_to_vec(&req),
    );
    match minga::GetClassTypesResponse::decode(&data[..]) {
        Ok(resp) => eprintln!("ClassTypes: {} types (decoded ok)", resp.class_types.len()),
        Err(_) => { eprintln!("ClassTypes: decode failed"); eprintln_hex("raw", &data); }
    }
}

// ── PeopleManager Extra ────────────────────────────────────────────────

#[test]
fn test_read_people_by_csv_hash() {
    let client = get_client();
    // Try field 1 as repeated string (matching our proto definition)
    let req = minga::ReadPeopleRequest {
        hash: vec![UUID.to_string()],
    };
    let data = grpc_call_raw(
        &client, "PeopleManager", "readPeople",
        &prost::Message::encode_to_vec(&req),
    );
    match minga::ReadPeopleResponse::decode(&data[..]) {
        Ok(resp) => {
            eprintln!("readPeople (typed): {} persons (decoded ok)", resp.person_list.len());
            for p in &resp.person_list {
                if let Some(id) = &p.identity {
                    eprintln!("  {} {} <{}>", id.first_name, id.last_name, id.email_address);
                }
            }
        }
        Err(_) => {
            eprintln!("readPeople (typed): decode failed ({} bytes)", data.len());
            eprintln_hex("raw", &data);
        }
    }
}

// ── Groups ─────────────────────────────────────────────────────────────

#[test]
fn test_get_person_groups() {
    let client = get_client();
    let data = grpc_call_raw(
        &client,
        "minga.group.MingaGroup",
        "GetPersonGroups",
        &uuid_payload(),
    );
    eprintln_hex("Groups", &data);
    eprintln!("Groups: {} bytes", data.len());
}
