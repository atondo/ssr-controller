use crate::connection::{classify_connection_transition, ConnectionPhase, ReconnectState};
use crate::protocol::{parse_response, HostCommand, NdjsonParser, ProtocolError};
use crate::serial::{rank_ports, PortCandidate};
use crate::storage::Storage;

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
    assert_eq!(response.ssr, 1);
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
fn host_commands_validate_bounds_and_serialize_ndjson() {
    assert_eq!(HostCommand::Ping.ndjson(), "{\"cmd\":\"PING\"}\n");
    assert_eq!(HostCommand::Status.ndjson(), "{\"cmd\":\"STATUS\"}\n");
    assert_eq!(
        HostCommand::Set { state: 1 }.ndjson(),
        "{\"cmd\":\"SET\",\"state\":1}\n"
    );
    assert!(HostCommand::Set { state: 2 }.validate().is_err());
    assert!(HostCommand::Pulse { ms: 0 }.validate().is_err());
    assert!(HostCommand::Pulse { ms: 600_001 }.validate().is_err());
    assert!(HostCommand::Pulse { ms: 600_000 }.validate().is_ok());
    assert!(HostCommand::Watchdog { ms: 60_001 }.validate().is_err());
    assert!(HostCommand::Watchdog { ms: 60_000 }.validate().is_ok());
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
        .insert_event("user", "SET", Some(1), None, None, None, None)
        .unwrap();
    storage
        .insert_event("user", "PULSE", None, Some(25), None, None, None)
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
        )
        .unwrap();
    let events = storage.list_events(10).unwrap();
    assert_eq!(events[2].state, Some(1));
    assert_eq!(events[2].pulse_ms, None);
    assert_eq!(events[1].pulse_ms, Some(25));
    assert_eq!(events[0].fault.as_deref(), Some("watchdog"));
    assert_eq!(events[0].raw_json.as_deref(), Some("{}"));
}
