use crate::connection::{classify_connection_transition, ConnectionPhase, ReconnectState};
use crate::protocol::{
    parse_node_update, parse_nodes_response, parse_response, HostCommand, NdjsonParser, Node,
    NodeInfoResponse, NodeUpdateEvent, Response,
};
use crate::serial::{available_ports, open_port, rank_ports, write_command, PortCandidate};
use crate::storage::Storage;
use serde::Serialize;
use serialport::SerialPort;
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

const MAX_PENDING_REMOTE: usize = 4;
pub(crate) const MAX_QUEUED_COMMANDS: usize = 64;
const NODES_POLL_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionState {
    pub phase: ConnectionPhase,
    pub port: Option<String>,
    pub error: Option<String>,
}

#[derive(Clone, Debug)]
enum WorkerCommand {
    Connect(Option<String>),
    ManualDisconnect,
}

#[derive(Clone, Debug)]
struct QueuedCommand {
    command: HostCommand,
    log: bool,
    msg_id: Option<u32>,
    started_at: Option<Instant>,
}

pub struct Controller {
    inner: Arc<Mutex<ControllerInner>>,
    storage: Arc<Storage>,
    database_path: PathBuf,
    nodes_changed: Arc<Condvar>,
}

struct ControllerInner {
    phase: ConnectionPhase,
    selected_port: Option<String>,
    connected_port: Option<String>,
    last_status: Option<Response>,
    error: Option<String>,
    queued_commands: Vec<QueuedCommand>,
    pending_commands: Vec<QueuedCommand>,
    controller_role: Option<String>,
    interval_synced: bool,
    nodes_request: u64,
    nodes_completed: u64,
    nodes_error: Option<String>,
}

impl Controller {
    pub fn initialize(app: &AppHandle) -> Result<Self, String> {
        let data_dir = app
            .path()
            .app_data_dir()
            .map_err(|error| error.to_string())?;
        std::fs::create_dir_all(&data_dir)
            .map_err(|error| format!("Could not create app data directory: {error}"))?;
        let database_path = data_dir.join("ssr-controller.db");
        let storage = Arc::new(Storage::open(&database_path).map_err(|error| error.to_string())?);
        let inner = Arc::new(Mutex::new(ControllerInner {
            phase: ConnectionPhase::ManuallyDisconnected,
            selected_port: None,
            connected_port: None,
            last_status: None,
            error: None,
            queued_commands: Vec::new(),
            pending_commands: Vec::new(),
            controller_role: None,
            interval_synced: false,
            nodes_request: 0,
            nodes_completed: 0,
            nodes_error: None,
        }));
        let controller = Self {
            inner,
            storage,
            database_path: database_path.clone(),
            nodes_changed: Arc::new(Condvar::new()),
        };
        controller.spawn_worker(app.clone());
        Ok(controller)
    }

    pub fn storage(&self) -> &Storage {
        &self.storage
    }

    pub fn database_path(&self) -> &PathBuf {
        &self.database_path
    }

    pub fn list_ports(&self) -> Result<Vec<PortCandidate>, String> {
        let last_port = self
            .storage
            .get_setting_optional("last_connected_port")
            .map_err(|e| e.to_string())?;
        let serial_number = self
            .storage
            .get_setting_optional("serial_number")
            .map_err(|e| e.to_string())?;
        available_ports(last_port.as_deref(), serial_number.as_deref())
            .map_err(|error| error.to_string())
    }

    pub fn connect(&self, port: Option<String>) -> Result<ConnectionState, String> {
        self.enqueue(WorkerCommand::Connect(port))
    }

    pub fn manual_disconnect(&self) -> Result<ConnectionState, String> {
        self.enqueue(WorkerCommand::ManualDisconnect)
    }

    pub fn status(&self) -> Result<Response, String> {
        self.enqueue_command(HostCommand::Status { target: None }, false)?;
        self.inner
            .lock()
            .map_err(|_| "Controller lock was poisoned")?
            .last_status
            .clone()
            .ok_or_else(|| "Controller status is not available yet".to_owned())
    }

    pub fn set_state(&self, state: bool) -> Result<(), String> {
        self.enqueue_user_command(HostCommand::Set {
            state: u8::from(state),
            target: None,
        })
    }

    pub fn pulse(&self, ms: u32) -> Result<(), String> {
        self.enqueue_user_command(HostCommand::Pulse { ms, target: None })
    }

    pub fn get_status_interval(&self) -> Result<u32, String> {
        self.storage
            .get_setting("status_interval_ms")
            .map_err(|error| error.to_string())?
            .parse()
            .map_err(|_| "Stored status interval is invalid".to_owned())
    }

    pub fn set_status_interval(&self, ms: u32) -> Result<(), String> {
        let command = HostCommand::SetInterval { ms };
        command.validate().map_err(|error| error.to_string())?;
        self.storage
            .set_setting("status_interval_ms", &ms.to_string())
            .map_err(|error| error.to_string())?;
        self.enqueue_command(command, false)
    }

    pub fn set_watchdog(&self, ms: u32) -> Result<(), String> {
        let command = HostCommand::Watchdog { ms, target: None };
        self.validate_user_command(&command)?;
        self.storage
            .set_setting("watchdog_preference", &ms.to_string())
            .map_err(|error| error.to_string())?;
        self.enqueue_command(command, true)
    }

    pub fn list_rooms(&self) -> Result<Vec<crate::storage::Room>, String> {
        self.storage.list_rooms().map_err(|error| error.to_string())
    }

    pub fn rename_room(&self, target: u32, device_name: String) -> Result<(), String> {
        self.storage
            .rename_room(&target.to_string(), &device_name)
            .map_err(|error| error.to_string())
    }

    pub fn status_target(&self, target: u32) -> Result<(), String> {
        self.enqueue_user_command(HostCommand::Status {
            target: Some(target),
        })
    }

    pub fn set_state_target(&self, target: u32, state: bool) -> Result<(), String> {
        let desired = u8::from(state);
        self.storage
            .set_desired_state(&target.to_string(), desired)
            .map_err(|error| error.to_string())?;
        self.enqueue_user_command(HostCommand::Set {
            state: desired,
            target: Some(target),
        })
    }

    pub fn pulse_target(&self, target: u32, ms: u32) -> Result<(), String> {
        self.enqueue_user_command(HostCommand::Pulse {
            ms,
            target: Some(target),
        })
    }

    pub fn set_watchdog_target(&self, target: u32, ms: u32) -> Result<(), String> {
        self.enqueue_user_command(HostCommand::Watchdog {
            ms,
            target: Some(target),
        })
    }

    pub fn provision_usb(
        &self,
        role: String,
        device_id: String,
        motel_id: u32,
        channel: u8,
        network_key: String,
    ) -> Result<(), String> {
        self.enqueue_user_command(HostCommand::Provision {
            role,
            device_id,
            motel_id,
            channel,
            network_key,
        })
    }

    pub fn refresh_nodes(&self) -> Result<Vec<crate::storage::Room>, String> {
        let request = {
            let mut inner = self
                .inner
                .lock()
                .map_err(|_| "Controller lock was poisoned")?;
            if inner.phase != ConnectionPhase::Connected {
                return Err("Controller is not connected".to_owned());
            }
            if inner
                .queued_commands
                .iter()
                .chain(inner.pending_commands.iter())
                .any(|item| matches!(item.command, HostCommand::Nodes))
            {
                return self.storage.list_rooms().map_err(|error| error.to_string());
            }
            inner.nodes_request += 1;
            inner.nodes_error = None;
            enqueue_queued_command_locked(&mut inner, HostCommand::Nodes, false)?;
            inner.nodes_request
        };
        let guard = self
            .inner
            .lock()
            .map_err(|_| "Controller lock was poisoned")?;
        let (guard, timeout) = self
            .nodes_changed
            .wait_timeout_while(guard, Duration::from_secs(5), |state| {
                state.nodes_completed < request
            })
            .map_err(|_| "Controller lock was poisoned")?;
        if guard.nodes_error.is_some() {
            return Err(guard.nodes_error.clone().unwrap());
        }
        drop(guard);
        if timeout.timed_out() {
            return Err("NODES response timed out".to_owned());
        }
        self.storage.list_rooms().map_err(|error| error.to_string())
    }

    fn enqueue_user_command(&self, command: HostCommand) -> Result<(), String> {
        self.validate_user_command(&command)?;
        self.enqueue_command(command, true)
    }

    fn validate_user_command(&self, command: &HostCommand) -> Result<(), String> {
        if let Err(error) = command.validate() {
            let _ = log_command(&self.storage, command, true, Some("validation_error"));
            return Err(error.to_string());
        }
        let role = self
            .inner
            .lock()
            .map_err(|_| "Controller lock was poisoned")?
            .controller_role
            .clone();
        if let Err(error) = validate_command_role(role.as_deref(), command) {
            let _ = log_command(&self.storage, command, true, Some(&error));
            return Err(error);
        }
        Ok(())
    }

    fn enqueue_command(&self, command: HostCommand, log: bool) -> Result<(), String> {
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| "Controller lock was poisoned")?;
        if inner.phase != ConnectionPhase::Connected {
            let error = "Controller is not connected".to_owned();
            if log {
                let _ = log_command(&self.storage, &command, true, Some(&error));
            }
            return Err(error);
        }
        if log && matches!(command, HostCommand::Pulse { .. }) {
            if inner
                .last_status
                .as_ref()
                .is_some_and(|status| status.pulse_active == Some(true))
            {
                return Err("A pulse is already active".to_owned());
            }
        }
        if let HostCommand::SetInterval { ms } = command {
            if inner
                .queued_commands
                .iter()
                .chain(inner.pending_commands.iter())
                .any(|item| matches!(item.command, HostCommand::SetInterval { ms: queued_ms } if queued_ms == ms))
            {
                inner.interval_synced = true;
                return Ok(());
            }
            inner.interval_synced = true;
        }
        enqueue_queued_command_locked(&mut inner, command, log)
    }

    fn enqueue(&self, command: WorkerCommand) -> Result<ConnectionState, String> {
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| "Controller lock was poisoned")?;
        match command {
            WorkerCommand::Connect(port) => {
                inner.selected_port = port;
                inner.phase = ConnectionPhase::Connecting;
                inner.error = None;
                inner.queued_commands.clear();
                inner.pending_commands.clear();
                inner.controller_role = None;
                inner.interval_synced = false;
            }
            WorkerCommand::ManualDisconnect => {
                inner.phase = ConnectionPhase::ManuallyDisconnected;
                inner.selected_port = None;
                inner.error = None;
                inner.queued_commands.clear();
                inner.pending_commands.clear();
                inner.controller_role = None;
                inner.interval_synced = false;
            }
        }
        Ok(ConnectionState {
            phase: inner.phase,
            port: inner.connected_port.clone(),
            error: inner.error.clone(),
        })
    }

    fn spawn_worker(&self, app: AppHandle) {
        let inner = Arc::clone(&self.inner);
        let storage = Arc::clone(&self.storage);
        let nodes_changed = Arc::clone(&self.nodes_changed);
        thread::spawn(move || worker_loop(app, inner, storage, nodes_changed));
    }
}

fn worker_loop(
    app: AppHandle,
    inner: Arc<Mutex<ControllerInner>>,
    storage: Arc<Storage>,
    nodes_changed: Arc<Condvar>,
) {
    let mut reconnect = ReconnectState::new();
    reconnect.manual_disconnect();
    let mut serial: Option<Box<dyn SerialPort>> = None;
    let mut parser = NdjsonParser::default();
    let mut next_attempt = Instant::now();
    let mut next_nodes_poll = Instant::now();
    let mut force_node_info = false;

    loop {
        for response in expire_pending_remote(&inner) {
            handle_response(&app, &inner, &storage, response);
        }

        let phase = inner.lock().expect("controller lock poisoned").phase;
        if phase == ConnectionPhase::ManuallyDisconnected {
            let disconnected = serial.take().is_some();
            reconnect.manual_disconnect();
            force_node_info = false;
            parser = NdjsonParser::default();
            if disconnected {
                transition(
                    &inner,
                    &app,
                    ConnectionPhase::ManuallyDisconnected,
                    None,
                    None,
                    reconnect.phase(),
                );
            }
        } else if matches!(
            phase,
            ConnectionPhase::Connecting | ConnectionPhase::Backoff
        ) {
            if matches!(phase, ConnectionPhase::Connecting)
                && reconnect.phase() != ConnectionPhase::Connecting
            {
                reconnect.explicit_connect();
                next_attempt = Instant::now();
            }
            if Instant::now() >= next_attempt {
                let requested_port = inner
                    .lock()
                    .expect("controller lock poisoned")
                    .selected_port
                    .clone();
                if try_connect(
                    &inner,
                    &storage,
                    &app,
                    &mut reconnect,
                    &mut serial,
                    requested_port,
                ) {
                    force_node_info = true;
                    parser = NdjsonParser::default();
                    if let Some(port) = serial.as_deref_mut() {
                        drain_serial(port);
                    }
                } else {
                    next_attempt = Instant::now() + reconnect.failure_delay();
                }
            }
        }

        if serial.is_some() && Instant::now() >= next_nodes_poll {
            let mut state = inner.lock().expect("controller lock poisoned");
            let busy = state
                .pending_commands
                .iter()
                .any(|item| item.command.target().is_some());
            let nodes_in_flight = state
                .queued_commands
                .iter()
                .chain(state.pending_commands.iter())
                .any(|item| matches!(item.command, HostCommand::Nodes));
            if state.controller_role.as_deref() == Some("MASTER") && !busy && !nodes_in_flight {
                let _ = enqueue_queued_command_locked(&mut state, HostCommand::Nodes, false);
            }
            drop(state);
            next_nodes_poll = Instant::now() + NODES_POLL_INTERVAL;
        }

        let mut io_failed = None;
        if let Some(port) = serial.as_deref_mut() {
            let has_pending = inner
                .lock()
                .expect("controller lock poisoned")
                .pending_commands
                .is_empty();
            let queued = if force_node_info && has_pending {
                force_node_info = false;
                Some(QueuedCommand {
                    command: HostCommand::NodeInfo,
                    log: false,
                    msg_id: None,
                    started_at: None,
                })
            } else {
                take_next_command(&inner)
            };
            if let Some(queued) = queued {
                let command = queued.command.clone();
                match write_command(port, &command) {
                    Ok(()) => {
                        #[cfg(debug_assertions)]
                        eprintln!("[TX] {}", sanitize_debug_line(&command.to_string()));
                        let mut queued = queued;
                        queued.started_at = Some(Instant::now());
                        inner
                            .lock()
                            .expect("controller lock poisoned")
                            .pending_commands
                            .push(queued);
                    }
                    Err(error) => {
                        let message = error.to_string();
                        if queued.log {
                            let _ = log_command(&storage, &queued.command, true, Some(&message));
                        }
                        io_failed = Some(message);
                    }
                }
            }

            if io_failed.is_none() {
                let mut buffer = [0_u8; 1024];
                match port.read(&mut buffer) {
                    Ok(0) => {}
                    Ok(count) => {
                        for parsed in parser.push(&buffer[..count]) {
                            match parsed {
                                Ok(line) => {
                                    #[cfg(debug_assertions)]
                                    eprintln!("[RX] {}", sanitize_debug_line(&line));
                                    handle_serial_line(
                                        &app,
                                        &inner,
                                        &storage,
                                        &nodes_changed,
                                        &line,
                                    )
                                }

                                Err(error) => {
                                    log_pending_failure(&inner, &storage, &error.to_string());
                                    emit_error(&inner, &app, error.to_string());
                                }
                            }
                        }
                    }
                    Err(error)
                        if matches!(
                            error.kind(),
                            io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                        ) => {}
                    Err(error) => io_failed = Some(error.to_string()),
                }
            }
        }
        if let Some(error) = io_failed {
            serial = None;
            parser = NdjsonParser::default();
            handle_disconnect(&inner, &storage, &app, &mut reconnect, Some(error));
            next_attempt = Instant::now() + reconnect.failure_delay();
        }

        thread::sleep(Duration::from_millis(10));
    }
}

fn drain_serial(port: &mut dyn SerialPort) {
    let mut buffer = [0_u8; 1024];
    loop {
        match port.read(&mut buffer) {
            Ok(0) => break,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                ) =>
            {
                break
            }
            Err(_) => break,
            Ok(_) => {}
        }
    }
}

fn try_connect(
    inner: &Arc<Mutex<ControllerInner>>,
    storage: &Storage,
    app: &AppHandle,
    reconnect: &mut ReconnectState,
    serial: &mut Option<Box<dyn SerialPort>>,
    requested_port: Option<String>,
) -> bool {
    let last = storage
        .get_setting_optional("last_connected_port")
        .ok()
        .flatten();
    let serial_number = storage.get_setting_optional("serial_number").ok().flatten();
    let candidates = available_ports(last.as_deref(), serial_number.as_deref()).unwrap_or_default();
    let ranked = if let Some(path) = requested_port {
        candidates
            .into_iter()
            .filter(|candidate| candidate.name == path)
            .collect::<Vec<_>>()
    } else {
        rank_ports(candidates, last.as_deref(), serial_number.as_deref())
    };
    let Some(candidate) = ranked.first().cloned() else {
        transition(
            inner,
            app,
            ConnectionPhase::Backoff,
            None,
            Some("No serial controller found".to_owned()),
            reconnect.phase(),
        );
        return false;
    };
    match open_port(&candidate.name) {
        Ok(port) => {
            *serial = Some(port);
            if let Ok(mut state) = inner.lock() {
                state.interval_synced = false;
            }
            let old = reconnect.phase();
            reconnect.connected();
            transition(
                inner,
                app,
                ConnectionPhase::Connected,
                Some(candidate.name.clone()),
                None,
                old,
            );
            let _ = storage.set_setting("last_connected_port", &candidate.name);
            if let Some(serial_number) = candidate.serial_number {
                let _ = storage.set_setting("serial_number", &serial_number);
            }
            if let Some(action) = classify_connection_transition(old, ConnectionPhase::Connected) {
                let _ = storage.log_transition(action);
            }
            true
        }
        Err(error) => {
            let message = error.to_string();
            transition(
                inner,
                app,
                ConnectionPhase::Backoff,
                None,
                Some(message),
                reconnect.phase(),
            );
            false
        }
    }
}

fn handle_disconnect(
    inner: &Arc<Mutex<ControllerInner>>,
    storage: &Storage,
    app: &AppHandle,
    reconnect: &mut ReconnectState,
    error: Option<String>,
) {
    let old = reconnect.phase();
    reconnect.disconnected();
    transition(inner, app, ConnectionPhase::Backoff, None, error, old);
    if let Some(action) = classify_connection_transition(old, ConnectionPhase::Backoff) {
        let _ = storage.log_transition(action);
    }
}

fn transition(
    inner: &Arc<Mutex<ControllerInner>>,
    app: &AppHandle,
    phase: ConnectionPhase,
    port: Option<String>,
    error: Option<String>,
    old: ConnectionPhase,
) {
    let changed = transition_inner(inner, phase, port, error, old);
    if changed {
        if let Ok(state) = inner.lock() {
            let _ = app.emit(
                "connection-state",
                ConnectionState {
                    phase,
                    port: state.connected_port.clone(),
                    error: state.error.clone(),
                },
            );
        }
    }
}

fn transition_inner(
    inner: &Arc<Mutex<ControllerInner>>,
    phase: ConnectionPhase,
    port: Option<String>,
    error: Option<String>,
    old: ConnectionPhase,
) -> bool {
    if let Ok(mut state) = inner.lock() {
        state.phase = phase;
        if phase != ConnectionPhase::Connected {
            state.pending_commands.clear();
            state.queued_commands.clear();
            state.interval_synced = false;
        }
        state.connected_port = if phase == ConnectionPhase::Connected {
            port
        } else {
            None
        };
        state.error = error;
        old != phase
    } else {
        false
    }
}

fn emit_error(inner: &Arc<Mutex<ControllerInner>>, app: &AppHandle, error: String) {
    if let Ok(mut state) = inner.lock() {
        state.error = Some(error.clone());
        let _ = app.emit(
            "connection-state",
            ConnectionState {
                phase: state.phase,
                port: state.connected_port.clone(),
                error: Some(error),
            },
        );
    }
}

fn handle_regular_response(
    app: &AppHandle,
    inner: &Arc<Mutex<ControllerInner>>,
    storage: &Storage,
    line: &str,
) {
    match parse_response(line) {
        Ok(response) => handle_response(app, inner, storage, response),
        Err(error) => {
            log_pending_failure(inner, storage, &error.to_string());
            emit_error(inner, app, error.to_string());
        }
    }
}

pub(crate) fn validate_command_role(
    role: Option<&str>,
    command: &HostCommand,
) -> Result<(), String> {
    let local_output = matches!(
        command,
        HostCommand::Set { target: None, .. }
            | HostCommand::Pulse { target: None, .. }
            | HostCommand::Watchdog { target: None, .. }
    );
    if role == Some("MASTER") && local_output {
        return Err("MASTER output commands require a numeric target".to_owned());
    }
    Ok(())
}

fn sanitize_debug_value(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(object) => {
            for (key, value) in object {
                if key.to_ascii_lowercase().contains("key") {
                    *value = serde_json::Value::String("[REDACTED]".to_owned());
                } else {
                    sanitize_debug_value(value);
                }
            }
        }
        serde_json::Value::Array(values) => values.iter_mut().for_each(sanitize_debug_value),
        _ => {}
    }
}

pub(crate) fn sanitize_debug_line(line: &str) -> String {
    match serde_json::from_str::<serde_json::Value>(line) {
        Ok(mut value) => {
            sanitize_debug_value(&mut value);
            value.to_string()
        }
        Err(_) => "[INVALID JSON REDACTED]".to_owned(),
    }
}

fn handle_serial_line(
    app: &AppHandle,
    inner: &Arc<Mutex<ControllerInner>>,
    storage: &Storage,
    nodes_changed: &Condvar,
    line: &str,
) {
    #[cfg(debug_assertions)]
    eprintln!("[EMIT] {}", sanitize_debug_line(line));
    let value: serde_json::Value = match serde_json::from_str(line) {
        Ok(value) => value,
        Err(error) => {
            log_pending_failure(inner, storage, &error.to_string());
            emit_error(inner, app, error.to_string());
            return;
        }
    };
    if value
        .get("role")
        .and_then(serde_json::Value::as_str)
        .is_some()
        && ["provisioned", "motel_id", "channel", "boot_id"]
            .iter()
            .any(|field| value.get(*field).is_some())
    {
        match serde_json::from_value::<NodeInfoResponse>(value) {
            Ok(info) => handle_node_info(app, inner, storage, info),
            Err(error) => emit_error(inner, app, error.to_string()),
        }
        return;
    }
    if value.get("event").and_then(serde_json::Value::as_str) == Some("NODE_UPDATE") {
        match parse_node_update(line) {
            Ok(event) => handle_node_update(app, inner, storage, event),
            Err(error) => emit_error(inner, app, error.to_string()),
        }
        return;
    }
    if value.get("nodes").is_some() {
        match parse_nodes_response(line) {
            Ok(response) if response.ok => {
                let _ = handle_nodes(app, inner, storage, nodes_changed, response.nodes);
            }
            Ok(response) => handle_nodes_error(
                inner,
                app,
                nodes_changed,
                response
                    .error
                    .unwrap_or_else(|| "Firmware rejected NODES".to_owned()),
            ),
            Err(error) => handle_nodes_error(inner, app, nodes_changed, error.to_string()),
        }
        return;
    }
    handle_regular_response(app, inner, storage, line);
}

fn handle_node_update(
    app: &AppHandle,
    inner: &Arc<Mutex<ControllerInner>>,
    storage: &Storage,
    event: NodeUpdateEvent,
) {
    reconcile_room(
        inner,
        storage,
        &event.device_id.to_string(),
        event.ssr,
        event.rssi,
        event.hops,
        event.online,
    );
    if let Ok(rooms) = storage.list_rooms() {
        let _ = app.emit("controller-rooms", rooms);
    }
}

fn handle_nodes(
    app: &AppHandle,
    inner: &Arc<Mutex<ControllerInner>>,
    storage: &Storage,
    nodes_changed: &Condvar,
    nodes: Vec<Node>,
) -> Result<(), String> {
    let result = storage.replace_rooms(
        &nodes
            .iter()
            .map(|node| crate::storage::RoomObservation {
                device_id: node.device_id.to_string(),
                ssr: node.ssr,
                rssi: node.rssi,
                hops: node.hops,
                online: node.online,
            })
            .collect::<Vec<_>>(),
    );
    if let Err(error) = result {
        let error = error.to_string();
        handle_nodes_error(inner, app, nodes_changed, error.clone());
        return Err(error);
    }
    let Ok(rooms) = storage.list_rooms() else {
        let error = "Could not list persisted rooms".to_owned();
        handle_nodes_error(inner, app, nodes_changed, error.clone());
        return Err(error);
    };
    if let Ok(mut state) = inner.lock() {
        let pending = state
            .pending_commands
            .iter()
            .position(|item| matches!(item.command, HostCommand::Nodes));
        if let Some(index) = pending {
            state.pending_commands.remove(index);
        }
        state.nodes_completed = state.nodes_request;
        state.nodes_error = None;
    }
    nodes_changed.notify_all();
    let _ = app.emit("controller-rooms", rooms);
    Ok(())
}

fn handle_nodes_error(
    inner: &Arc<Mutex<ControllerInner>>,
    app: &AppHandle,
    nodes_changed: &Condvar,
    error: String,
) {
    if let Ok(mut state) = inner.lock() {
        if let Some(index) = state
            .pending_commands
            .iter()
            .position(|item| matches!(item.command, HostCommand::Nodes))
        {
            state.pending_commands.remove(index);
        }
        state.nodes_completed = state.nodes_request;
        state.nodes_error = Some(error.clone());
    }
    nodes_changed.notify_all();
    let _ = app.emit("controller-nodes-error", error.clone());
    emit_error(inner, app, error);
}

fn apply_node_info(
    state: &mut ControllerInner,
    info: NodeInfoResponse,
    status_interval_ms: u32,
) -> Response {
    let role = info.role;
    state.controller_role = role.clone();
    if let Some(index) = state
        .pending_commands
        .iter()
        .position(|item| matches!(item.command, HostCommand::NodeInfo))
    {
        state.pending_commands.remove(index);
    }
    if !state.interval_synced {
        state.interval_synced = true;
        let mut startup = vec![QueuedCommand {
            command: HostCommand::SetInterval {
                ms: status_interval_ms,
            },
            log: false,
            msg_id: None,
            started_at: None,
        }];
        if role.as_deref() == Some("MASTER") {
            startup.push(QueuedCommand {
                command: HostCommand::Nodes,
                log: false,
                msg_id: None,
                started_at: None,
            });
        }
        startup.push(QueuedCommand {
            command: HostCommand::Status { target: None },
            log: false,
            msg_id: None,
            started_at: None,
        });
        let available = MAX_QUEUED_COMMANDS.saturating_sub(state.queued_commands.len());
        state
            .queued_commands
            .splice(0..0, startup.into_iter().take(available));
    }
    let mut response = state.last_status.clone().unwrap_or_else(empty_response);
    response.role = role;
    state.last_status = Some(response.clone());
    response
}

fn empty_response() -> Response {
    Response {
        ok: true,
        ssr: None,
        pulse_active: None,
        watchdog_ms: None,
        uptime_ms: None,
        fault: None,
        error: None,
        role: None,
        device_id: None,
        target: None,
        rssi: None,
        hops: None,
        action: None,
        msg_id: None,
    }
}

fn handle_node_info(
    app: &AppHandle,
    inner: &Arc<Mutex<ControllerInner>>,
    storage: &Storage,
    info: NodeInfoResponse,
) {
    let response = if let Ok(mut state) = inner.lock() {
        let status_interval_ms = storage
            .get_setting("status_interval_ms")
            .ok()
            .and_then(|value| value.parse().ok())
            .filter(|ms| (2_000..=60_000).contains(ms))
            .unwrap_or(5_000);
        apply_node_info(&mut state, info, status_interval_ms)
    } else {
        return;
    };
    let _ = app.emit("controller-status", response);
}

fn handle_response(
    app: &AppHandle,
    inner: &Arc<Mutex<ControllerInner>>,
    storage: &Storage,
    response: Response,
) {
    if response.is_pending() {
        let target = response
            .target
            .or_else(|| active_unidentified_remote_target(inner));
        bind_pending_msg_id(inner, response.msg_id, target);
        let mut response = response;
        response.target = target;
        if response.target.is_some() {
            let _ = app.emit("controller-status", response);
        }
        return;
    }
    if response.target.is_some() && !response.is_terminal() {
        eprintln!(
            "Ignoring non-terminal remote response without ACK/TIMEOUT action: msg_id={:?}",
            response.msg_id
        );
        return;
    }

    let mut response = response;
    let pending = take_pending_for(
        inner,
        response.msg_id,
        response.target,
        response.is_timeout(),
    );
    if pending.is_none() && (response.is_terminal() || response.msg_id.is_some()) {
        eprintln!("Ignoring unmatched terminal msg_id={:?}", response.msg_id);
        return;
    }
    if response.target.is_none() {
        response.target = pending.as_ref().and_then(|item| item.command.target());
    }
    if response.msg_id.is_none() {
        response.msg_id = pending.as_ref().and_then(|item| item.msg_id);
    }
    let raw = serde_json::to_string(&response).ok();
    if let Some(pending) = pending.as_ref() {
        if response.ok {
            let _ = log_command(storage, &pending.command, pending.log, raw.as_deref());
        } else {
            let error = response
                .error
                .as_deref()
                .unwrap_or("Firmware rejected command");
            let _ = log_command(storage, &pending.command, pending.log, Some(error));
        }
    }
    if response.is_timeout() {
        let device_id = response.target.map(|id| id.to_string());
        let detail = match (response.msg_id, response.error.as_deref()) {
            (Some(msg_id), Some(error)) => format!("{error}; msg_id={msg_id}"),
            (Some(msg_id), None) => format!("msg_id={msg_id}"),
            (None, Some(error)) => error.to_owned(),
            (None, None) => "Remote command timed out".to_owned(),
        };
        let _ = storage.insert_event(
            "firmware",
            "TIMEOUT",
            None,
            None,
            None,
            Some(&detail),
            raw.as_deref(),
            device_id.as_deref(),
        );
    }

    if pending.is_some()
        && inner
            .lock()
            .is_ok_and(|state| state.controller_role.as_deref() == Some("MASTER"))
    {
        if response.ok && !response.is_timeout() {
            if let (Some(target), Some(ssr), Some(rssi), Some(hops)) =
                (response.target, response.ssr, response.rssi, response.hops)
            {
                reconcile_room(
                    inner,
                    storage,
                    &target.to_string(),
                    ssr,
                    Some(rssi),
                    Some(hops),
                    true,
                );
            }
            update_room_terminal_state(app, storage, response.target, true);
        } else {
            update_room_terminal_state(app, storage, response.target, false);
        }
    }
    let fault = response.fault.as_deref().unwrap_or_default();
    if !fault.is_empty() {
        let device_id = response.target.map(|id| id.to_string());
        let _ = storage.insert_event(
            "firmware",
            "FAULT",
            response.ssr.map(i64::from),
            None,
            response.watchdog_ms.map(i64::from),
            Some(fault),
            raw.as_deref(),
            device_id.as_deref(),
        );
        let _ = app.emit("controller-fault", fault);
    }
    if response.target.is_none() {
        let mut response = response;
        if let Ok(mut state) = inner.lock() {
            if response.role.is_some() {
                state.controller_role = response.role.clone();
            } else {
                response.role = state.controller_role.clone();
            }
            state.last_status = Some(response.clone());
        }
        let _ = app.emit("controller-status", response);
        return;
    }
    let _ = app.emit("controller-status", response);
}

#[cfg(test)]
pub(crate) struct ControllerHarness {
    inner: Arc<Mutex<ControllerInner>>,
    storage: Storage,
    emitted_status: Response,
    emitted_rooms: Vec<crate::storage::Room>,
}

#[cfg(test)]
impl ControllerHarness {
    pub(crate) fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(ControllerInner {
                phase: ConnectionPhase::Connected,
                selected_port: None,
                connected_port: None,
                last_status: None,
                error: None,
                queued_commands: Vec::new(),
                pending_commands: vec![QueuedCommand {
                    command: HostCommand::NodeInfo,
                    log: false,
                    msg_id: None,
                    started_at: None,
                }],
                controller_role: None,
                interval_synced: false,
                nodes_request: 0,
                nodes_completed: 0,
                nodes_error: None,
            })),
            storage: Storage::open_in_memory().expect("in-memory storage"),
            emitted_status: empty_response(),
            emitted_rooms: Vec::new(),
        }
    }

    #[cfg(unix)]
    pub(crate) fn receive_pty(&mut self, lines: &[&str]) {
        use std::io::{Read, Write};

        let (mut peer, slave) = serialport::TTYPort::pair().expect("PTY pair");
        let mut port = open_port(&slave.name().expect("PTY path")).expect("open PTY");
        for line in lines {
            peer.write_all(line.as_bytes()).unwrap();
            peer.write_all(b"\n").unwrap();
        }
        let mut parser = NdjsonParser::default();
        let mut received = 0;
        while received < lines.len() {
            let mut chunk = [0; 128];
            match port.read(&mut chunk) {
                Ok(0) => panic!("PTY closed before all responses arrived"),
                Ok(count) => {
                    for parsed in parser.push(&chunk[..count]) {
                        self.receive(&parsed.expect("valid NDJSON"));
                        received += 1;
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::TimedOut => {
                    panic!(
                        "PTY timed out after {received} of {} responses",
                        lines.len()
                    )
                }
                Err(error) => panic!("read PTY: {error}"),
            }
        }
    }

    pub(crate) fn queue_remote(&self, command: HostCommand) {
        let target = command.target().expect("remote target");
        self.storage
            .set_desired_state(&target.to_string(), 0)
            .unwrap();
        let mut state = self.inner.lock().unwrap();
        state
            .pending_commands
            .retain(|item| item.command.target().is_some());
        state.controller_role = Some("MASTER".to_owned());
        state.pending_commands.push(QueuedCommand {
            command,
            log: true,
            msg_id: None,
            started_at: Some(Instant::now()),
        });
    }

    pub(crate) fn receive(&mut self, line: &str) {
        let value: serde_json::Value = serde_json::from_str(line).expect("valid JSON");
        if value
            .get("role")
            .and_then(serde_json::Value::as_str)
            .is_some()
            && ["provisioned", "motel_id", "channel", "boot_id"]
                .iter()
                .any(|field| value.get(*field).is_some())
        {
            let info = serde_json::from_value(value).expect("valid node info");
            self.emitted_status = apply_node_info(&mut self.inner.lock().unwrap(), info, 5_000);
            return;
        }
        if value.get("event").and_then(serde_json::Value::as_str) == Some("NODE_UPDATE") {
            let event = parse_node_update(line).expect("valid NODE_UPDATE event");
            reconcile_room(
                &self.inner,
                &self.storage,
                &event.device_id.to_string(),
                event.ssr,
                event.rssi,
                event.hops,
                event.online,
            );
            self.emitted_rooms = self.storage.list_rooms().expect("list rooms");
            return;
        }
        if value.get("nodes").is_some() {
            let nodes = parse_nodes_response(line).expect("valid NODES response");
            assert!(nodes.ok, "{}", nodes.error.unwrap_or_default());
            self.storage
                .replace_rooms(
                    &nodes
                        .nodes
                        .iter()
                        .map(|node| crate::storage::RoomObservation {
                            device_id: node.device_id.to_string(),
                            ssr: node.ssr,
                            rssi: node.rssi,
                            hops: node.hops,
                            online: node.online,
                        })
                        .collect::<Vec<_>>(),
                )
                .expect("persist NODES snapshot");
            self.emitted_rooms = self.storage.list_rooms().expect("list rooms");
            return;
        }
        let mut response = parse_response(line).expect("valid response");
        if response.is_pending() {
            let target = response
                .target
                .or_else(|| active_unidentified_remote_target(&self.inner));
            bind_pending_msg_id(&self.inner, response.msg_id, target);
            response.target = target;
            self.emitted_status = response;
            return;
        }
        let pending = take_pending_for(
            &self.inner,
            response.msg_id,
            response.target,
            response.is_timeout(),
        );
        if pending.is_none() && (response.is_terminal() || response.msg_id.is_some()) {
            panic!("terminal response must match pending command");
        }
        if pending.is_none() {
            self.emitted_status = response;
            return;
        }
        if response.target.is_none() {
            response.target = pending.as_ref().and_then(|item| item.command.target());
        }
        if response.msg_id.is_none() {
            response.msg_id = pending.as_ref().and_then(|item| item.msg_id);
        }
        let raw = serde_json::to_string(&response).ok();
        if let Some(pending) = pending.as_ref() {
            let error = response
                .error
                .as_deref()
                .or_else(|| (!response.ok).then_some("Firmware rejected command"));
            let _ = log_command(
                &self.storage,
                &pending.command,
                pending.log,
                if response.ok { raw.as_deref() } else { error },
            );
        }
        if response.is_timeout() {
            let device_id = response.target.map(|id| id.to_string());
            let detail = match (response.msg_id, response.error.as_deref()) {
                (Some(msg_id), Some(error)) => format!("{error}; msg_id={msg_id}"),
                (Some(msg_id), None) => format!("msg_id={msg_id}"),
                (None, Some(error)) => error.to_owned(),
                (None, None) => "Remote command timed out".to_owned(),
            };
            let _ = self.storage.insert_event(
                "firmware",
                "TIMEOUT",
                None,
                None,
                None,
                Some(&detail),
                raw.as_deref(),
                device_id.as_deref(),
            );
        }
        if let Some(target) = response.target {
            let online = response.ok && !response.is_timeout();
            self.storage
                .set_room_online(&target.to_string(), online)
                .unwrap();
            if let (true, Some(ssr)) = (online, response.ssr) {
                self.storage
                    .update_room_observation(
                        &target.to_string(),
                        ssr,
                        response.rssi,
                        response.hops,
                        true,
                    )
                    .unwrap();
            }
        }
        let mut state = self.inner.lock().unwrap();
        if response.target.is_none() {
            if response.role.is_some() {
                state.controller_role = response.role.clone();
            } else {
                response.role = state.controller_role.clone();
            }
            state.last_status = Some(response.clone());
        }
        self.emitted_status = response;
    }

    pub(crate) fn role(&self) -> Option<String> {
        self.inner.lock().unwrap().controller_role.clone()
    }

    pub(crate) fn emitted_status(&self) -> &Response {
        &self.emitted_status
    }

    pub(crate) fn last_status(&self) -> Response {
        self.inner
            .lock()
            .unwrap()
            .last_status
            .clone()
            .expect("status")
    }

    pub(crate) fn queued_commands(&self) -> Vec<String> {
        self.inner
            .lock()
            .unwrap()
            .queued_commands
            .iter()
            .map(|queued| queued.command.to_string())
            .collect()
    }

    #[cfg(unix)]
    pub(crate) fn count_serialized_set_intervals(&self) -> usize {
        let mut commands = Vec::new();
        while let Some(command) = self.next_command() {
            commands.push(command);
        }
        commands
            .iter()
            .filter(|command| command.contains(r#""cmd":"SET_INTERVAL""#))
            .count()
    }

    pub(crate) fn room(&self, device_id: &str) -> Option<crate::storage::Room> {
        self.storage.get_room(device_id).unwrap()
    }

    pub(crate) fn emitted_rooms(&self) -> &[crate::storage::Room] {
        &self.emitted_rooms
    }

    pub(crate) fn rename_room(&self, device_id: &str, name: &str) {
        self.storage.rename_room(device_id, name).unwrap();
    }

    pub(crate) fn set_desired_state(&self, device_id: &str, state: u8) {
        self.storage.set_desired_state(device_id, state).unwrap();
    }

    pub(crate) fn pending_count(&self) -> usize {
        self.inner.lock().unwrap().pending_commands.len()
    }

    pub(crate) fn queue_nodes(&self) {
        self.inner
            .lock()
            .unwrap()
            .queued_commands
            .push(QueuedCommand {
                command: HostCommand::Nodes,
                log: false,
                msg_id: None,
                started_at: None,
            });
    }

    pub(crate) fn next_command(&self) -> Option<String> {
        take_next_command(&self.inner).map(|item| item.command.to_string())
    }

    pub(crate) fn expire_remote(&mut self) {
        self.expire_remote_commands(1);
    }

    pub(crate) fn expire_remote_commands(&mut self, count: usize) -> Vec<Response> {
        {
            let mut state = self.inner.lock().unwrap();
            let mut expired = 0;
            for item in state.pending_commands.iter_mut() {
                if item.command.target().is_some() && expired < count {
                    item.started_at = Some(Instant::now() - Duration::from_secs(7));
                    expired += 1;
                }
            }
            assert_eq!(expired, count, "not enough remote commands to expire");
        }
        let responses = expire_pending_remote(&self.inner);
        for response in &responses {
            let pending = take_pending_for(&self.inner, response.msg_id, response.target, true)
                .expect("expired pending remains removable");
            let _ = log_command(
                &self.storage,
                &pending.command,
                pending.log,
                response.error.as_deref(),
            );
            if let Some(target) = response.target {
                self.storage
                    .set_room_online(&target.to_string(), false)
                    .unwrap();
            }
        }
        self.emitted_status = responses.last().cloned().unwrap_or_else(empty_response);
        responses
    }

    pub(crate) fn transition_to(&self, phase: ConnectionPhase) {
        let old = self.inner.lock().unwrap().phase;
        transition_inner(&self.inner, phase, None, None, old);
    }

    pub(crate) fn enqueue_for_test(&self, target: u32) -> Result<(), String> {
        enqueue_queued_command(
            &self.inner,
            HostCommand::Set {
                state: 1,
                target: Some(target),
            },
            true,
        )
    }

    pub(crate) fn queue_counts(&self) -> (usize, usize) {
        let state = self.inner.lock().unwrap();
        (state.pending_commands.len(), state.queued_commands.len())
    }

    pub(crate) fn events(&self) -> Vec<crate::storage::Event> {
        self.storage.list_events(20).unwrap()
    }
}

fn active_unidentified_remote_target(inner: &Arc<Mutex<ControllerInner>>) -> Option<u32> {
    let state = inner.lock().ok()?;
    let mut pending = state
        .pending_commands
        .iter()
        .filter(|item| item.command.target().is_some() && item.msg_id.is_none());
    let target = pending.next()?.command.target();
    pending.next().is_none().then_some(target).flatten()
}

fn update_room_terminal_state(
    app: &AppHandle,
    storage: &Storage,
    target: Option<u32>,
    online: bool,
) {
    if let Some(target) = target {
        let _ = storage.set_room_online(&target.to_string(), online);
    }
    if let Ok(rooms) = storage.list_rooms() {
        let _ = app.emit("controller-rooms", rooms);
    }
}

fn reconcile_room(
    inner: &Arc<Mutex<ControllerInner>>,
    storage: &Storage,
    device_id: &str,
    ssr: u8,
    rssi: Option<i16>,
    hops: Option<u8>,
    online: bool,
) {
    let _ = storage.update_room_observation(device_id, ssr, rssi, hops, online);
    let Some(room) = storage.get_room(device_id).ok().flatten() else {
        return;
    };
    if !online
        || !room
            .reported_ssr
            .is_some_and(|reported| reported != room.desired_ssr)
    {
        return;
    }
    let Ok(target) = device_id.parse::<u32>() else {
        return;
    };
    let Ok(mut state) = inner.lock() else { return };
    let desired = room.desired_ssr as u8;
    let already_queued = state
        .queued_commands
        .iter()
        .chain(state.pending_commands.iter())
        .any(|item| {
            matches!(item.command, HostCommand::Set { state, target: Some(id) }
                if id == target && state == desired)
        });
    if already_queued {
        return;
    }
    if enqueue_queued_command_locked(
        &mut state,
        HostCommand::Set {
            state: desired,
            target: Some(target),
        },
        true,
    )
    .is_err()
    {
        return;
    }
    let _ = storage.insert_event(
        "reconcile",
        "SET",
        Some(i64::from(desired)),
        None,
        None,
        None,
        None,
        Some(device_id),
    );
}

fn take_next_command(inner: &Arc<Mutex<ControllerInner>>) -> Option<QueuedCommand> {
    let mut state = inner.lock().ok()?;
    let remote_pending_count = state
        .pending_commands
        .iter()
        .filter(|item| item.command.target().is_some())
        .count();
    let has_unidentified_pending = state
        .pending_commands
        .iter()
        .any(|item| item.msg_id.is_none());
    let index = state.queued_commands.iter().position(|item| {
        let Some(target) = item.command.target() else {
            return !has_unidentified_pending && remote_pending_count == 0;
        };
        !has_unidentified_pending
            && remote_pending_count < MAX_PENDING_REMOTE
            && state
                .pending_commands
                .iter()
                .all(|pending| pending.command.target() != Some(target))
    })?;
    Some(state.queued_commands.remove(index))
}

fn expire_pending_remote(inner: &Arc<Mutex<ControllerInner>>) -> Vec<Response> {
    let Ok(state) = inner.lock() else {
        return Vec::new();
    };
    state
        .pending_commands
        .iter()
        .filter(|item| {
            item.command.target().is_some()
                && item
                    .started_at
                    .is_some_and(|started| started.elapsed() >= Duration::from_secs(6))
        })
        .map(|pending| {
            let mut response = empty_response();
            response.ok = false;
            response.action = Some("TIMEOUT".to_owned());
            response.target = pending.command.target();
            response.msg_id = pending.msg_id;
            response.error = Some("Remote command timed out".to_owned());
            response
        })
        .collect()
}

#[cfg(test)]
fn enqueue_queued_command(
    inner: &Arc<Mutex<ControllerInner>>,
    command: HostCommand,
    log: bool,
) -> Result<(), String> {
    let mut state = inner.lock().map_err(|_| "Controller lock was poisoned")?;
    enqueue_queued_command_locked(&mut state, command, log)
}

fn enqueue_queued_command_locked(
    state: &mut ControllerInner,
    command: HostCommand,
    log: bool,
) -> Result<(), String> {
    if state.queued_commands.len() >= MAX_QUEUED_COMMANDS {
        return Err("command queue full (max 64)".to_owned());
    }
    state.queued_commands.push(QueuedCommand {
        command,
        log,
        msg_id: None,
        started_at: None,
    });
    Ok(())
}

fn bind_pending_msg_id(
    inner: &Arc<Mutex<ControllerInner>>,
    msg_id: Option<u32>,
    target: Option<u32>,
) {
    let Some(msg_id) = msg_id else {
        eprintln!("Ignoring remote PENDING without msg_id");
        return;
    };
    let Ok(mut state) = inner.lock() else { return };
    let Some(index) = state.pending_commands.iter().position(|item| {
        item.command.target().is_some()
            && item.msg_id.is_none()
            && target.is_none_or(|id| item.command.target() == Some(id))
    }) else {
        eprintln!("Ignoring unmatched remote PENDING msg_id={msg_id} target={target:?}");
        return;
    };
    state.pending_commands[index].msg_id = Some(msg_id);
}

fn take_pending_for(
    inner: &Arc<Mutex<ControllerInner>>,
    msg_id: Option<u32>,
    target: Option<u32>,
    remote_without_id: bool,
) -> Option<QueuedCommand> {
    let mut state = inner.lock().ok()?;
    let index = if let Some(msg_id) = msg_id {
        state.pending_commands.iter().position(|item| {
            item.msg_id == Some(msg_id) && target.is_none_or(|id| item.command.target() == Some(id))
        })?
    } else if let Some(target) = target.filter(|_| remote_without_id) {
        state
            .pending_commands
            .iter()
            .position(|item| item.command.target() == Some(target))?
    } else if remote_without_id {
        state
            .pending_commands
            .iter()
            .position(|item| item.command.target().is_some())?
    } else {
        state
            .pending_commands
            .iter()
            .position(|item| item.command.target().is_none() && item.msg_id.is_none())?
    };
    Some(state.pending_commands.remove(index))
}

fn log_pending_failure(inner: &Arc<Mutex<ControllerInner>>, storage: &Storage, error: &str) {
    let pending = inner.lock().ok().and_then(|mut state| {
        let index = state
            .pending_commands
            .iter()
            .position(|item| item.msg_id.is_none())?;
        Some(state.pending_commands.remove(index))
    });
    if let Some(pending) = pending {
        let _ = log_command(storage, &pending.command, pending.log, Some(error));
    }
}

fn log_command(
    storage: &Storage,
    command: &HostCommand,
    log: bool,
    raw: Option<&str>,
) -> Result<(), crate::storage::StorageError> {
    if !log {
        return Ok(());
    }
    let (action, state, pulse_ms, watchdog_ms) = match command {
        HostCommand::Set { state, .. } => ("SET", Some(i64::from(*state)), None, None),
        HostCommand::Pulse { ms, .. } => ("PULSE", None, Some(i64::from(*ms)), None),
        HostCommand::Watchdog { ms, .. } => ("WATCHDOG", None, None, Some(i64::from(*ms))),
        _ => return Ok(()),
    };
    storage.insert_event(
        "user",
        action,
        state,
        pulse_ms,
        watchdog_ms,
        None,
        raw,
        command.target().map(|id| id.to_string()).as_deref(),
    )
}
