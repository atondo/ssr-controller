use crate::connection::{classify_connection_transition, ConnectionPhase, ReconnectState};
use crate::protocol::{parse_response, HostCommand, NdjsonParser, ProtocolError};
use crate::serial::{open_port, rank_ports, write_command, PortCandidate};
use crate::storage::Storage;

#[test]
fn default_capability_has_only_minimal_event_permissions_for_main_window() {
    let capability: serde_json::Value =
        serde_json::from_str(include_str!("../capabilities/default.json"))
            .expect("default capability must be valid JSON");

    assert_eq!(capability["windows"], serde_json::json!(["main"]));
    assert_eq!(
        capability["permissions"],
        serde_json::json!(["core:event:allow-listen", "core:event:allow-unlisten"])
    );
    assert!(capability.get("scopes").is_none());

    let permissions = capability["permissions"]
        .as_array()
        .expect("permissions must be an array");
    let allowed = ["core:event:allow-listen", "core:event:allow-unlisten"];
    assert!(permissions.iter().all(|permission| permission
        .as_str()
        .is_some_and(|value| allowed.contains(&value))));
    assert!(permissions.iter().all(|permission| {
        let value = permission.as_str().expect("permission must be a string");
        !value.contains('*') && value != "core:default" && !value.contains("event:allow-emit")
    }));
}

#[test]
fn reconnect_backoff_is_one_two_then_five_seconds() {
    let mut state = ReconnectState::new();
    assert_eq!(state.failure_delay(), std::time::Duration::from_secs(1));
    assert_eq!(state.failure_delay(), std::time::Duration::from_secs(2));
    assert_eq!(state.failure_delay(), std::time::Duration::from_secs(5));
    assert_eq!(state.failure_delay(), std::time::Duration::from_secs(5));
}

#[test]
fn manual_disconnect_pauses_reconnect_until_explicit_connect() {
    let mut state = ReconnectState::new();
    state.manual_disconnect();
    assert_eq!(state.phase(), ConnectionPhase::ManuallyDisconnected);
    assert_eq!(state.failure_delay(), std::time::Duration::ZERO);
    state.explicit_connect();
    assert_eq!(state.phase(), ConnectionPhase::Connecting);
    assert_eq!(state.failure_delay(), std::time::Duration::from_secs(1));
}

#[test]
fn port_ranking_prefers_saved_port_then_serial_then_exact_usb_then_other() {
    let ports = vec![
        PortCandidate::new("/dev/ttyUSB0", None, 0x1234, 0x5678),
        PortCandidate::new("/dev/ttyACM9", Some("old"), 0x303a, 0x1001),
        PortCandidate::new("/dev/ttyACM2", Some("saved-serial"), 0x303a, 0x0002),
        PortCandidate::new("/dev/ttyACM0", Some("last"), 0x1111, 0x2222),
    ];
    let ranked = rank_ports(ports, Some("/dev/ttyACM0"), Some("saved-serial"));
    assert_eq!(
        ranked
            .iter()
            .map(|port| port.name.as_str())
            .collect::<Vec<_>>(),
        vec![
            "/dev/ttyACM0",
            "/dev/ttyACM2",
            "/dev/ttyACM9",
            "/dev/ttyUSB0"
        ]
    );
}

#[test]
fn parser_accepts_complete_protocol_response_and_rejects_invalid_ranges() {
    let response = parse_response(r#"{"ok":true,"ssr":1,"pulse_active":false,"watchdog_ms":5000,"uptime_ms":1234,"fault":""}"#).unwrap();
    assert!(response.ok);
    assert_eq!(response.ssr, Some(1));
    assert!(matches!(
        parse_response(
            r#"{"ok":true,"ssr":2,"pulse_active":false,"watchdog_ms":0,"uptime_ms":1,"fault":""}"#
        ),
        Err(ProtocolError::InvalidSsr(2))
    ));
    assert!(matches!(
        parse_response(
            r#"{"ok":true,"ssr":0,"pulse_active":false,"watchdog_ms":60001,"uptime_ms":1,"fault":""}"#
        ),
        Err(ProtocolError::InvalidWatchdog(60_001))
    ));
}

#[test]
fn ndjson_parser_handles_partial_lines_and_discards_oversized_input() {
    let mut parser = NdjsonParser::new(16);
    assert!(parser.push(b"{\"ok\":").is_empty());
    let completed = parser
        .push(b"true}\n")
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(completed, vec!["{\"ok\":true}"]);
    assert!(matches!(
        parser.push(&[b'x'; 17]).as_slice(),
        [Err(ProtocolError::LineTooLong)]
    ));
    assert!(parser.push(b"\n").is_empty());
}

#[test]
fn ndjson_parser_returns_every_line_from_a_chunk() {
    let mut parser = NdjsonParser::default();
    let lines = parser
        .push(b"{\"a\":1}\n{\"b\":2}\n")
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(lines, vec!["{\"a\":1}", "{\"b\":2}"]);
}

#[test]
fn ndjson_parser_handles_one_byte_fragmentation_crlf_and_recovery() {
    let input = b"{\"ok\":true,\"ssr\":0,\"pulse_active\":false,\"watchdog_ms\":0,\"uptime_ms\":1,\"fault\":\"\"}\r\nnot-json\n{\"ok\":false,\"ssr\":1,\"pulse_active\":false,\"watchdog_ms\":0,\"uptime_ms\":2,\"fault\":\"\"}\r\n";
    let mut parser = NdjsonParser::default();
    let mut lines = Vec::new();
    for byte in input {
        lines.extend(parser.push(std::slice::from_ref(byte)));
    }
    let lines = lines
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .expect("fragments should form valid lines");
    assert_eq!(lines.len(), 3);
    assert!(lines[0].contains("\"ok\":true"));
    assert_eq!(lines[1], "not-json");
    assert!(lines[2].contains("\"ok\":false"));
    assert!(parse_response(&lines[0]).is_ok());
    assert!(parse_response(&lines[1]).is_err());
    assert!(parse_response(&lines[2]).is_ok());
}

#[test]
fn ndjson_parser_recovers_after_malformed_utf8_and_truncated_lines() {
    let mut parser = NdjsonParser::default();
    let output = parser.push(b"\xff\n{\"ok\":true}\npartial");
    assert!(matches!(
        output.as_slice(),
        [Err(ProtocolError::InvalidUtf8), Ok(_)]
    ));
    let completed = parser.push(b"\n");
    assert_eq!(completed[0].as_deref().ok(), Some("partial"));
    assert!(parser.push(b"{\"ok\":").is_empty());
}

#[test]
fn ndjson_parser_limits_then_recovers_at_next_line() {
    let mut parser = NdjsonParser::new(4);
    assert!(matches!(
        parser.push(b"12345").as_slice(),
        [Err(ProtocolError::LineTooLong)]
    ));
    assert!(parser.push(b"ignored\n").is_empty());
    assert_eq!(parser.push(b"next\n")[0].as_deref().ok(), Some("next"));
}

#[cfg(unix)]
#[test]
fn serialport_pty_transports_ndjson_without_toggling_modem_control() {
    use serialport::SerialPort;
    use std::io::{Read, Write};

    let (mut peer, slave) = serialport::TTYPort::pair().expect("PTY pair");
    let path = slave.name().expect("PTY slave path");
    let mut opened = open_port(&path).expect("open PTY");
    write_command(opened.as_mut(), &HostCommand::Ping { target: None }).expect("write command");

    let mut command = [0; 32];
    let count = peer.read(&mut command).expect("read command from PTY");
    assert_eq!(&command[..count], b"{\"cmd\":\"PING\"}\n");

    peer.write_all(b"{\"ok\":true,\"ssr\":0,\"pulse_active\":false,")
        .unwrap();
    peer.write_all(b"\"watchdog_ms\":0,\"uptime_ms\":1,\"fault\":\"\"}\r\n")
        .unwrap();
    let mut response = Vec::new();
    loop {
        let mut chunk = [0; 8];
        match opened.read(&mut chunk) {
            Ok(0) => break,
            Ok(count) => response.extend_from_slice(&chunk[..count]),
            Err(error) if error.kind() == std::io::ErrorKind::TimedOut => break,
            Err(error) => panic!("read response: {error}"),
        }
    }
    let parsed = NdjsonParser::default().push(&response);
    let line = parsed[0].as_deref().expect("parse response");
    assert!(parse_response(line).is_ok());
}

#[cfg(unix)]
#[test]
fn serialport_pty_disconnect_returns_clean_eof() {
    use serialport::SerialPort;
    use std::io::Read;

    let (_host, peer) = serialport::TTYPort::pair().expect("PTY pair");
    let mut opened = open_port(&peer.name().expect("PTY path")).expect("open PTY");
    drop(peer);

    let mut buffer = [0; 1];
    match opened.read(&mut buffer) {
        Ok(0) => {}
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::BrokenPipe | std::io::ErrorKind::ConnectionReset
            ) => {}
        Err(error) if error.kind() == std::io::ErrorKind::TimedOut => {}
        Err(error) => panic!("unexpected disconnect error: {error}"),
        Ok(_) => panic!("unexpected data after disconnect"),
    }
}

#[test]
fn host_commands_validate_bounds_and_serialize_ndjson() {
    assert_eq!(
        HostCommand::Ping { target: None }.ndjson(),
        "{\"cmd\":\"PING\"}\n"
    );
    assert_eq!(
        HostCommand::Status { target: None }.ndjson(),
        "{\"cmd\":\"STATUS\"}\n"
    );
    assert_eq!(
        HostCommand::Set {
            state: 1,
            target: None
        }
        .ndjson(),
        "{\"cmd\":\"SET\",\"state\":1}\n"
    );
    assert!(HostCommand::Set {
        state: 2,
        target: None
    }
    .validate()
    .is_err());
    assert!(HostCommand::Pulse {
        ms: 0,
        target: None
    }
    .validate()
    .is_err());
    assert!(HostCommand::Pulse {
        ms: 600_001,
        target: None
    }
    .validate()
    .is_err());
    assert!(HostCommand::Pulse {
        ms: 600_000,
        target: None
    }
    .validate()
    .is_ok());
    assert!(HostCommand::Watchdog {
        ms: 60_001,
        target: None
    }
    .validate()
    .is_err());
    assert!(HostCommand::Watchdog {
        ms: 60_000,
        target: None
    }
    .validate()
    .is_ok());
}

#[test]
fn connection_logging_classifies_only_disconnect_and_reconnect_transitions() {
    assert_eq!(
        classify_connection_transition(ConnectionPhase::Connected, ConnectionPhase::Backoff),
        Some("DISCONNECT")
    );
    assert_eq!(
        classify_connection_transition(
            ConnectionPhase::Connected,
            ConnectionPhase::ManuallyDisconnected
        ),
        Some("DISCONNECT")
    );
    assert_eq!(
        classify_connection_transition(ConnectionPhase::Backoff, ConnectionPhase::Backoff),
        None
    );
    assert_eq!(
        classify_connection_transition(ConnectionPhase::Backoff, ConnectionPhase::Connected),
        Some("RECONNECT")
    );
    assert_eq!(
        classify_connection_transition(ConnectionPhase::Connecting, ConnectionPhase::Connected),
        None
    );
}

#[test]
fn settings_persist_and_connection_retry_events_are_filtered() {
    let storage = Storage::open_in_memory().unwrap();
    assert_eq!(storage.get_setting("watchdog_preference").unwrap(), "0");
    storage.set_setting("watchdog_preference", "15000").unwrap();
    storage
        .set_setting("last_connected_port", "/dev/ttyACM0")
        .unwrap();
    storage.set_setting("serial_number", "serial-1").unwrap();
    assert_eq!(storage.get_setting("watchdog_preference").unwrap(), "15000");
    storage.log_transition("RETRY").unwrap();
    storage.log_transition("DISCONNECT").unwrap();
    storage.log_transition("RECONNECT").unwrap();
    let events = storage.list_events(10).unwrap();
    assert_eq!(
        events
            .iter()
            .map(|event| event.action.as_str())
            .collect::<Vec<_>>(),
        vec!["RECONNECT", "DISCONNECT"]
    );
    assert_eq!(storage.list_settings().unwrap().len(), 3);
}

#[test]
fn event_rows_preserve_only_context_for_each_command() {
    let storage = Storage::open_in_memory().unwrap();
    storage
        .insert_event("user", "SET", Some(1), None, None, None, None, Some("7"))
        .unwrap();
    storage
        .insert_event("user", "PULSE", None, Some(25), None, None, None, None)
        .unwrap();
    storage
        .insert_event(
            "firmware",
            "FAULT",
            Some(0),
            None,
            Some(5000),
            Some("watchdog"),
            Some("{}"),
            None,
        )
        .unwrap();
    let events = storage.list_events(10).unwrap();
    assert_eq!(events[2].state, Some(1));
    assert_eq!(events[2].pulse_ms, None);
    assert_eq!(events[1].pulse_ms, Some(25));
    assert_eq!(events[0].fault.as_deref(), Some("watchdog"));
    assert_eq!(events[0].raw_json.as_deref(), Some("{}"));
}

#[test]
fn pending_and_ack_are_correlated_without_terminating_on_pending() {
    let pending = parse_response(r#"{"ok":true,"action":"PENDING","msg_id":41,"ssr":0,"pulse_active":false,"watchdog_ms":0,"uptime_ms":1,"fault":""}"#).unwrap();
    assert!(pending.is_pending());
    assert!(!pending.is_terminal());
    let ack = parse_response(r#"{"ok":true,"action":"ACK","msg_id":41,"target":7,"rssi":-60,"hops":1,"ssr":1,"pulse_active":false,"watchdog_ms":0,"uptime_ms":2,"fault":""}"#).unwrap();
    assert!(ack.is_terminal());
    assert_eq!(ack.msg_id, Some(41));
    assert_eq!(ack.target, Some(7));
}

#[test]
fn remote_and_provision_commands_match_exact_firmware_fields() {
    assert_eq!(
        HostCommand::Set {
            state: 1,
            target: Some(7)
        }
        .ndjson(),
        "{\"cmd\":\"SET\",\"state\":1,\"target\":7}\n"
    );
    let command = HostCommand::Provision {
        role: "NODE".to_owned(),
        device_id: "7".to_owned(),
        motel_id: 12,
        channel: 6,
        network_key: "01".repeat(32),
    };
    let text = command.ndjson();
    assert!(text.contains("\"device_id\":\"7\""));
    assert!(text.contains("\"motel_id\":12"));
    assert!(text.contains("\"channel\":6"));
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&text)
            .unwrap()
            .as_object()
            .unwrap()
            .len(),
        6
    );
}

#[test]
fn room_migration_preserves_v1_events_and_tracks_reconciliation() {
    let directory = std::env::temp_dir().join(format!("ssr-phase2-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("db.sqlite");
    {
        let connection = rusqlite::Connection::open(&path).unwrap();
        connection.execute_batch("CREATE TABLE events (id INTEGER PRIMARY KEY, ts_utc TEXT NOT NULL, source TEXT NOT NULL, action TEXT NOT NULL, state INTEGER, pulse_ms INTEGER, watchdog_ms INTEGER, fault TEXT, raw_json TEXT); CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL); INSERT INTO events VALUES (1, 'old', 'user', 'SET', 1, NULL, NULL, NULL, NULL);").unwrap();
    }
    let storage = Storage::open(&path).unwrap();
    assert_eq!(storage.list_events(10).unwrap()[0].device_id, None);
    storage.set_desired_state("7", 1).unwrap();
    storage
        .update_room_observation("7", 0, -55, 2, true)
        .unwrap();
    let room = storage.get_room("7").unwrap().unwrap();
    assert_eq!(room.desired_state, 1);
    assert_eq!(room.last_known_state, Some(0));
    assert!(room.online);
    storage
        .insert_event(
            "reconcile",
            "SET",
            Some(1),
            None,
            None,
            None,
            None,
            Some("7"),
        )
        .unwrap();
    assert_eq!(
        storage.list_events(10).unwrap()[0].device_id.as_deref(),
        Some("7")
    );
    let _ = std::fs::remove_dir_all(directory);
}
