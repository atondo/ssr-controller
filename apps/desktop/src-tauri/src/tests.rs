use crate::connection::{classify_connection_transition, ConnectionPhase, ReconnectState};
use crate::controller::ControllerHarness;
use crate::protocol::{
    parse_node_update, parse_response, HostCommand, NdjsonParser, ProtocolError,
};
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
fn node_update_parser_accepts_optional_radio_fields_and_rejects_invalid_ssr() {
    let event = parse_node_update(
        r#"{"event":"NODE_UPDATE","device_id":101,"online":true,"ssr":1,"rssi":-49,"hops":0}"#,
    )
    .unwrap();
    assert_eq!(event.device_id, 101);
    assert_eq!(event.ssr, 1);
    assert_eq!(event.rssi, Some(-49));
    assert_eq!(event.hops, Some(0));
    assert!(
        parse_node_update(r#"{"event":"NODE_UPDATE","device_id":102,"online":false,"ssr":0}"#,)
            .is_ok()
    );
    assert!(matches!(
        parse_node_update(r#"{"event":"NODE_UPDATE","device_id":101,"online":true,"ssr":2}"#,),
        Err(ProtocolError::InvalidSsr(2))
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

#[cfg(unix)]
#[test]
fn master_node_info_status_and_nodes_update_authoritative_state_and_rooms() {
    let mut harness = ControllerHarness::new();
    let node_info = r#"{"ok":true,"provisioned":true,"role":"MASTER","device_id":1,"motel_id":9,"channel":4,"boot_id":17}"#;
    let status = r#"{"ok":true,"role":"MASTER","device_id":1,"ssr":0,"pulse_active":false,"watchdog_ms":0,"uptime_ms":42,"fault":""}"#;
    let nodes =
        r#"{"ok":true,"nodes":[{"device_id":7,"online":true,"ssr":1,"hops":2,"rssi":-61}]}"#;

    harness.receive_pty(&[node_info]);
    assert_eq!(harness.role().as_deref(), Some("MASTER"));
    assert_eq!(harness.emitted_status().role.as_deref(), Some("MASTER"));
    assert_eq!(
        harness.queued_commands(),
        vec![
            "{\"cmd\":\"SET_INTERVAL\",\"ms\":5000}",
            "{\"cmd\":\"NODES\"}",
            "{\"cmd\":\"STATUS\"}",
        ]
    );

    harness.receive_pty(&[status]);
    assert_eq!(harness.role().as_deref(), Some("MASTER"));
    assert_eq!(harness.last_status().role.as_deref(), Some("MASTER"));

    harness.receive_pty(&[nodes]);
    let room = harness
        .room("7")
        .expect("MASTER NODES response populates room");
    assert!(room.online);
    assert_eq!(room.reported_ssr, Some(1));
    assert_eq!(room.rssi, Some(-61));
    assert_eq!(room.hops, Some(2));
}

#[cfg(unix)]
#[test]
fn repeated_set_interval_ack_with_role_does_not_resync_interval() {
    let mut harness = ControllerHarness::new();
    let responses = [
        r#"{"ok":true,"provisioned":true,"role":"MASTER","device_id":1,"motel_id":9,"channel":4,"boot_id":17}"#,
        r#"{"ok":true,"role":"MASTER","device_id":1,"ssr":0,"pulse_active":false,"watchdog_ms":0,"uptime_ms":100,"fault":"","action":"SET_INTERVAL"}"#,
        r#"{"ok":true,"role":"MASTER","device_id":1,"ssr":0,"pulse_active":false,"watchdog_ms":0,"uptime_ms":200,"fault":"","action":"SET_INTERVAL"}"#,
    ];

    harness.receive_pty(&responses);

    assert!(harness.count_serialized_set_intervals() <= 1);
}

#[cfg(unix)]
#[test]
fn nodes_pty_replaces_rooms_for_empty_and_three_node_snapshots() {
    use crate::protocol::parse_nodes_response;
    use serialport::SerialPort;
    use std::io::{Read, Write};

    let empty = r#"{"ok":true,"nodes":[]}"#;
    let three = r#"{"ok":true,"nodes":[{"device_id":101,"online":true,"ssr":false},{"device_id":102,"online":true,"ssr":1,"hops":1,"rssi":-60},{"device_id":103,"online":false,"ssr":true,"hops":2,"rssi":-80}]}"#;
    let (mut peer, slave) = serialport::TTYPort::pair().expect("PTY pair");
    let mut port = open_port(&slave.name().expect("PTY path")).expect("open PTY");
    peer.write_all(format!("{empty}\n{three}\n").as_bytes())
        .unwrap();
    let mut buffer = [0; 512];
    let count = port.read(&mut buffer).expect("read responses");
    let lines = NdjsonParser::default().push(&buffer[..count]);
    let parsed = lines
        .into_iter()
        .map(|line| parse_nodes_response(&line.unwrap()).unwrap())
        .collect::<Vec<_>>();

    assert!(parsed[0].ok && parsed[0].nodes.is_empty());
    assert_eq!(parsed[1].nodes.len(), 3);
    assert_eq!(parsed[1].nodes[0].ssr, 0);
    assert_eq!(parsed[1].nodes[2].ssr, 1);
}

#[cfg(unix)]
#[test]
fn node_update_push_preserves_custom_name_and_desired_state_and_emits_rooms() {
    let mut harness = ControllerHarness::new();
    harness.receive_pty(&[
        r#"{"ok":true,"nodes":[{"device_id":101,"online":true,"ssr":0,"hops":1,"rssi":-50}]}"#,
    ]);
    harness.rename_room("101", "Office");
    harness.set_desired_state("101", 1);

    harness.receive_pty(&[
        r#"{"event":"NODE_UPDATE","device_id":101,"online":true,"ssr":1,"rssi":-49,"hops":0}"#,
    ]);

    let room = harness.room("101").expect("updated room");
    assert_eq!(room.device_name, "Office");
    assert_eq!(room.desired_ssr, 1);
    assert_eq!(room.reported_ssr, Some(1));
    assert_eq!(harness.emitted_rooms(), &[room]);
}

#[cfg(unix)]
#[test]
fn concurrent_remote_timeout_does_not_block_other_target_ack() {
    let mut harness = ControllerHarness::new();
    harness.queue_remote(HostCommand::Set {
        state: 1,
        target: Some(101),
    });
    harness.queue_remote(HostCommand::Set {
        state: 1,
        target: Some(102),
    });
    harness.receive_pty(&[
        r#"{"ok":true,"action":"PENDING","msg_id":41,"target":101}"#,
        r#"{"ok":true,"action":"PENDING","msg_id":42,"target":102}"#,
        r#"{"ok":false,"action":"TIMEOUT","msg_id":41,"target":101,"error":"mesh timeout"}"#,
        r#"{"ok":true,"action":"ACK","msg_id":42,"target":102,"ssr":1,"rssi":-60,"hops":1}"#,
    ]);

    assert_eq!(harness.pending_count(), 0);
    assert!(!harness.room("101").unwrap().online);
    assert!(harness.room("102").unwrap().online);
    assert_eq!(harness.room("102").unwrap().reported_ssr, Some(1));
}

#[cfg(unix)]
#[test]
fn node_update_reconciles_different_desired_state_without_duplicate_set() {
    let mut harness = ControllerHarness::new();
    harness.set_desired_state("101", 1);

    harness.receive_pty(&[
        r#"{"event":"NODE_UPDATE","device_id":101,"online":true,"ssr":0,"rssi":-49,"hops":0}"#,
        r#"{"event":"NODE_UPDATE","device_id":101,"online":true,"ssr":0,"rssi":-48,"hops":0}"#,
    ]);

    assert_eq!(
        harness.queued_commands(),
        vec![r#"{"cmd":"SET","state":1,"target":101}"#]
    );
}

#[cfg(unix)]
#[test]
fn remote_pending_then_ack_matches_msg_id_and_updates_room() {
    let mut harness = ControllerHarness::new();
    harness.queue_remote(HostCommand::Set {
        state: 1,
        target: Some(7),
    });
    harness.receive_pty(&[
        r#"{"ok":true,"action":"PENDING","msg_id":41,"ssr":0,"pulse_active":false,"watchdog_ms":0,"uptime_ms":1,"fault":""}"#,
        r#"{"ok":true,"action":"ACK","msg_id":41,"rssi":-60,"hops":1,"ssr":1,"pulse_active":false,"watchdog_ms":0,"uptime_ms":2,"fault":""}"#,
    ]);

    assert_eq!(harness.emitted_status().target, Some(7));
    assert_eq!(harness.emitted_status().msg_id, Some(41));
    assert_eq!(harness.emitted_status().action.as_deref(), Some("ACK"));
    assert_eq!(harness.pending_count(), 0);
    assert_eq!(harness.room("7").unwrap().reported_ssr, Some(1));
    assert_eq!(
        harness.events()[0]
            .raw_json
            .as_deref()
            .unwrap()
            .contains("\"target\":7"),
        true
    );
}

#[cfg(unix)]
#[test]
fn remote_pending_then_timeout_recovers_target_when_firmware_omits_it() {
    let mut harness = ControllerHarness::new();
    harness.queue_remote(HostCommand::Pulse {
        ms: 25,
        target: Some(8),
    });
    harness.receive_pty(&[
        r#"{"ok":true,"action":"PENDING","msg_id":42,"ssr":0,"pulse_active":false,"watchdog_ms":0,"uptime_ms":1,"fault":""}"#,
        r#"{"ok":false,"action":"TIMEOUT","msg_id":42,"error":"mesh timeout"}"#,
    ]);

    assert_eq!(harness.emitted_status().target, Some(8));
    assert_eq!(harness.emitted_status().msg_id, Some(42));
    assert!(!harness.room("8").unwrap().online);
    assert_eq!(harness.pending_count(), 0);
    let timeout = harness
        .events()
        .into_iter()
        .find(|event| event.action == "TIMEOUT")
        .expect("remote TIMEOUT event");
    assert_eq!(timeout.device_id.as_deref(), Some("8"));
    assert!(timeout
        .fault
        .as_deref()
        .is_some_and(|error| error.contains("msg_id=42")));
    assert!(timeout
        .raw_json
        .as_deref()
        .is_some_and(|raw| raw.contains("42") && raw.contains("8")));
}

#[cfg(unix)]
#[test]
fn remote_timeout_is_correlated_in_storage_while_nominal_ack_is_not() {
    let mut harness = ControllerHarness::new();
    harness.queue_remote(HostCommand::Set {
        state: 1,
        target: Some(8),
    });
    harness.receive_pty(&[
        r#"{"ok":true,"action":"PENDING","msg_id":42,"target":8}"#,
        r#"{"ok":false,"action":"TIMEOUT","msg_id":42,"target":8,"error":"mesh timeout"}"#,
    ]);

    let timeout = harness
        .events()
        .into_iter()
        .find(|event| event.action == "TIMEOUT")
        .expect("remote TIMEOUT event");
    assert_eq!(timeout.device_id.as_deref(), Some("8"));
    assert!(timeout
        .fault
        .as_deref()
        .is_some_and(|error| error.contains("msg_id=42")));
    assert!(timeout
        .raw_json
        .as_deref()
        .is_some_and(|raw| raw.contains("42") && raw.contains("8")));

    harness.queue_remote(HostCommand::Set {
        state: 1,
        target: Some(9),
    });
    harness.receive_pty(&[
        r#"{"ok":true,"action":"PENDING","msg_id":43,"target":9}"#,
        r#"{"ok":true,"action":"ACK","msg_id":43,"target":9,"ssr":1,"rssi":-60,"hops":1}"#,
    ]);

    assert!(!harness.events().iter().any(|event| event.action == "ACK"));
}

#[cfg(unix)]
#[test]
fn host_timeout_without_terminal_line_clears_remote_and_unblocks_nodes() {
    let mut harness = ControllerHarness::new();
    harness.queue_remote(HostCommand::Watchdog {
        ms: 5_000,
        target: Some(9),
    });
    harness.receive_pty(&[r#"{"ok":true,"action":"PENDING","msg_id":43}"#]);
    harness.queue_nodes();

    harness.expire_remote();

    assert_eq!(harness.emitted_status().target, Some(9));
    assert_eq!(harness.emitted_status().action.as_deref(), Some("TIMEOUT"));
    assert_eq!(harness.pending_count(), 0);
    assert_eq!(
        harness.next_command().as_deref(),
        Some("{\"cmd\":\"NODES\"}")
    );
    assert!(!harness.room("9").unwrap().online);
}

#[test]
fn debug_trace_sanitizer_keeps_target_metadata_and_redacts_secrets() {
    let line = crate::controller::sanitize_debug_line(
        r#"{"cmd":"PROVISION","role":"NODE","target":7,"network_key":"secret","nested":{"api_key":"hidden","state":1}}"#,
    );

    assert!(line.contains(r#""cmd":"PROVISION""#));
    assert!(line.contains(r#""target":7"#));
    assert!(line.contains(r#""network_key":"[REDACTED]""#));
    assert!(line.contains(r#""api_key":"[REDACTED]""#));
    assert!(line.contains(r#""state":1"#));
    assert!(!line.contains("secret"));
    assert!(!line.contains("hidden"));
    assert_eq!(
        crate::controller::sanitize_debug_line(
            &HostCommand::Set {
                state: 1,
                target: Some(7),
            }
            .to_string()
        ),
        r#"{"cmd":"SET","state":1,"target":7}"#
    );
}

#[test]
fn master_rejects_local_output_commands_without_target() {
    assert!(crate::controller::validate_command_role(
        Some("MASTER"),
        &HostCommand::Set {
            state: 1,
            target: None,
        }
    )
    .is_err());
    assert!(crate::controller::validate_command_role(
        Some("MASTER"),
        &HostCommand::Set {
            state: 1,
            target: Some(7),
        }
    )
    .is_ok());
    assert!(crate::controller::validate_command_role(
        Some("NODE"),
        &HostCommand::Set {
            state: 1,
            target: None,
        }
    )
    .is_ok());
}

#[test]
fn disconnected_transition_purges_pending_and_queued_commands() {
    let harness = ControllerHarness::new();
    harness.enqueue_for_test(101).unwrap();
    assert_eq!(harness.queue_counts(), (1, 1));

    harness.transition_to(ConnectionPhase::Backoff);

    assert_eq!(harness.queue_counts(), (0, 0));
}

#[test]
fn host_expiration_clears_every_elapsed_remote_command_in_one_tick() {
    let mut harness = ControllerHarness::new();
    harness.queue_remote(HostCommand::Set {
        state: 1,
        target: Some(101),
    });
    harness.queue_remote(HostCommand::Set {
        state: 1,
        target: Some(102),
    });

    let responses = harness.expire_remote_commands(2);

    assert_eq!(responses.len(), 2);
    assert!(responses
        .iter()
        .all(|response| response.action.as_deref() == Some("TIMEOUT")));
    assert_eq!(harness.pending_count(), 0);
    assert!(!harness.room("101").unwrap().online);
    assert!(!harness.room("102").unwrap().online);
}

#[test]
fn command_queue_rejects_item_65_with_clear_error() {
    use crate::controller::MAX_QUEUED_COMMANDS;

    let harness = ControllerHarness::new();
    for target in 1..=MAX_QUEUED_COMMANDS {
        harness.enqueue_for_test(target as u32).unwrap();
    }

    assert_eq!(
        harness.enqueue_for_test(65).unwrap_err(),
        "command queue full (max 64)"
    );
    assert_eq!(harness.queue_counts().1, MAX_QUEUED_COMMANDS);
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
    assert_eq!(
        HostCommand::SetInterval { ms: 5_000 }.ndjson(),
        "{\"cmd\":\"SET_INTERVAL\",\"ms\":5000}\n"
    );
    assert!(HostCommand::SetInterval { ms: 1_999 }.validate().is_err());
    assert!(HostCommand::SetInterval { ms: 2_000 }.validate().is_ok());
    assert!(HostCommand::SetInterval { ms: 60_000 }.validate().is_ok());
    assert!(HostCommand::SetInterval { ms: 60_001 }.validate().is_err());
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
    assert_eq!(storage.get_setting("status_interval_ms").unwrap(), "5000");
    storage.set_setting("watchdog_preference", "15000").unwrap();
    storage.set_setting("status_interval_ms", "7000").unwrap();
    assert_eq!(storage.get_setting("status_interval_ms").unwrap(), "7000");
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
    assert_eq!(storage.list_settings().unwrap().len(), 4);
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
fn prune_events_keeps_latest_rows_by_id() {
    let storage = Storage::open_in_memory().unwrap();
    for index in 1..=5 {
        storage
            .insert_event(
                "test",
                &format!("EVENT_{index}"),
                None,
                None,
                None,
                None,
                None,
                None,
            )
            .unwrap();
    }

    assert_eq!(storage.prune_events(3).unwrap(), 2);

    let events = storage.list_events(10).unwrap();
    assert_eq!(events.len(), 3);
    assert_eq!(
        events
            .iter()
            .map(|event| event.action.as_str())
            .collect::<Vec<_>>(),
        vec!["EVENT_5", "EVENT_4", "EVENT_3"]
    );
    assert_eq!(
        events.iter().map(|event| event.id).collect::<Vec<_>>(),
        vec![5, 4, 3]
    );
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
fn existing_database_preserves_events_and_tracks_reconciliation() {
    let directory = std::env::temp_dir().join(format!("ssr-phase2-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("db.sqlite");
    {
        let connection = rusqlite::Connection::open(&path).unwrap();
        connection.execute_batch("CREATE TABLE events (id INTEGER PRIMARY KEY, ts_utc TEXT NOT NULL, source TEXT NOT NULL, action TEXT NOT NULL, state INTEGER, pulse_ms INTEGER, watchdog_ms INTEGER, fault TEXT, raw_json TEXT); CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL); CREATE TABLE rooms (device_id TEXT PRIMARY KEY, device_name TEXT NOT NULL, desired_ssr INTEGER NOT NULL DEFAULT 0, reported_ssr INTEGER, rssi INTEGER, hops INTEGER, online INTEGER NOT NULL DEFAULT 0, last_seen_utc TEXT); INSERT INTO events VALUES (1, 'old', 'user', 'SET', 1, NULL, NULL, NULL, NULL); INSERT INTO rooms(device_id, device_name, desired_ssr, reported_ssr, online) VALUES ('7', 'Office', 1, 0, 1);").unwrap();
    }
    let storage = Storage::open(&path).unwrap();
    assert_eq!(storage.list_events(10).unwrap()[0].device_id, None);
    storage.set_desired_state("7", 1).unwrap();
    storage
        .update_room_observation("7", 0, Some(-55), Some(2), true)
        .unwrap();
    let room = storage.get_room("7").unwrap().unwrap();
    assert_eq!(room.desired_ssr, 1);
    assert_eq!(room.reported_ssr, Some(0));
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

#[test]
fn database_journal_mode_is_wal() {
    let directory = std::env::temp_dir().join(format!("ssr-wal-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("db.sqlite");
    let storage = Storage::open(&path).unwrap();

    assert_eq!(storage.journal_mode_for_test().unwrap(), "wal");

    drop(storage);
    let _ = std::fs::remove_dir_all(directory);
}
