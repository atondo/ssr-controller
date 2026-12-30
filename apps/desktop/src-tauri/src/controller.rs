use crate::connection::{classify_connection_transition, ConnectionPhase, ReconnectState};
use crate::protocol::{
    parse_nodes_response, parse_response, HostCommand, NdjsonParser, Node, NodeInfoResponse,
    Response,
};
use crate::serial::{available_ports, open_port, rank_ports, write_command, PortCandidate};
use crate::storage::Storage;
use serde::Serialize;
use serialport::SerialPort;
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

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
}

pub struct Controller {
    inner: Arc<Mutex<ControllerInner>>,
    storage: Arc<Storage>,
    database_path: PathBuf,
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
        }));
        let controller = Self {
            inner,
            storage,
            database_path: database_path.clone(),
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

    pub fn refresh_nodes(&self) -> Result<(), String> {
        self.enqueue_command(HostCommand::Nodes, false)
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
        inner.queued_commands.push(QueuedCommand {
            command,
            log,
            msg_id: None,
        });
        Ok(())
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
            }
            WorkerCommand::ManualDisconnect => {
                inner.phase = ConnectionPhase::ManuallyDisconnected;
                inner.selected_port = None;
                inner.error = None;
                inner.queued_commands.clear();
                inner.pending_commands.clear();
                inner.controller_role = None;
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
        thread::spawn(move || worker_loop(app, inner, storage));
    }
}

fn worker_loop(app: AppHandle, inner: Arc<Mutex<ControllerInner>>, storage: Arc<Storage>) {
    let mut reconnect = ReconnectState::new();
    reconnect.manual_disconnect();
    let mut serial: Option<Box<dyn SerialPort>> = None;
    let mut parser = NdjsonParser::default();
    let mut next_attempt = Instant::now();
    let mut force_status = false;

    loop {
        let phase = inner.lock().expect("controller lock poisoned").phase;
        if phase == ConnectionPhase::ManuallyDisconnected {
            let disconnected = serial.take().is_some();
            reconnect.manual_disconnect();
            force_status = false;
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
                    force_status = true;
                    parser = NdjsonParser::default();
                } else {
                    next_attempt = Instant::now() + reconnect.failure_delay();
                }
            }
        }

        let mut io_failed = None;
        if let Some(port) = serial.as_deref_mut() {
            let queued = if force_status {
                force_status = false;
                Some(QueuedCommand {
                    command: HostCommand::NodeInfo,
                    log: false,
                    msg_id: None,
                })
            } else {
                take_next_command(&inner)
            };
            if let Some(queued) = queued {
                let command = queued.command.clone();
                match write_command(port, &command) {
                    Ok(()) => {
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
                let mut buffer = [0_u8; 256];
                match port.read(&mut buffer) {
                    Ok(0) => {}
                    Ok(count) => {
                        for parsed in parser.push(&buffer[..count]) {
                            match parsed {
                                Ok(line) => {
                                    if let Ok(info) =
                                        serde_json::from_str::<NodeInfoResponse>(&line)
                                    {
                                        if info.role.is_some() {
                                            handle_node_info(&inner, info);
                                        } else {
                                            handle_regular_response(&app, &inner, &storage, &line);
                                        }
                                    } else if let Ok(nodes) = parse_nodes_response(&line) {
                                        handle_nodes(&app, &inner, &storage, nodes.nodes);
                                    } else {
                                        handle_regular_response(&app, &inner, &storage, &line);
                                    }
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
    if let Ok(mut state) = inner.lock() {
        state.phase = phase;
        state.connected_port = if phase == ConnectionPhase::Connected {
            port
        } else {
            None
        };
        state.error = error;
        if old != phase {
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

fn handle_nodes(
    app: &AppHandle,
    inner: &Arc<Mutex<ControllerInner>>,
    storage: &Storage,
    nodes: Vec<Node>,
) {
    if !inner
        .lock()
        .is_ok_and(|state| state.controller_role.as_deref() == Some("MASTER"))
    {
        return;
    }
    for node in nodes {
        reconcile_room(
            app,
            inner,
            storage,
            &node.device_id.to_string(),
            node.ssr,
            node.rssi,
            node.hops,
            node.online,
        );
    }
}

fn handle_node_info(inner: &Arc<Mutex<ControllerInner>>, info: NodeInfoResponse) {
    if let Ok(mut state) = inner.lock() {
        state.controller_role = info.role;
        if !state.pending_commands.is_empty() {
            state.pending_commands.remove(0);
        }
        state.queued_commands.insert(
            0,
            QueuedCommand {
                command: HostCommand::Status { target: None },
                log: false,
                msg_id: None,
            },
        );
    }
}

fn handle_response(
    app: &AppHandle,
    inner: &Arc<Mutex<ControllerInner>>,
    storage: &Storage,
    response: Response,
) {
    if response.is_pending() {
        bind_pending_msg_id(inner, response.msg_id);
        return;
    }
    if response.target.is_some() && !response.is_terminal() {
        eprintln!(
            "Ignoring non-terminal remote response without ACK/TIMEOUT action: msg_id={:?}",
            response.msg_id
        );
        return;
    }

    let raw = serde_json::to_string(&response).ok();
    let pending = take_pending(inner, response.msg_id);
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

    if pending.is_some()
        && inner
            .lock()
            .is_ok_and(|state| state.controller_role.as_deref() == Some("MASTER"))
    {
        if let (Some(target), Some(ssr), Some(rssi), Some(hops)) =
            (response.target, response.ssr, response.rssi, response.hops)
        {
            reconcile_room(
                app,
                inner,
                storage,
                &target.to_string(),
                ssr,
                rssi,
                hops,
                true,
            );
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
        if let Ok(mut state) = inner.lock() {
            state.last_status = Some(response.clone());
        }
    }
    let _ = app.emit("controller-status", response);
}

fn reconcile_room(
    _app: &AppHandle,
    inner: &Arc<Mutex<ControllerInner>>,
    storage: &Storage,
    device_id: &str,
    ssr: u8,
    rssi: i16,
    hops: u8,
    online: bool,
) {
    let _ = storage.update_room_observation(device_id, ssr, rssi, hops, online);
    let needs_reconcile = storage
        .get_room(device_id)
        .ok()
        .flatten()
        .is_some_and(|room| online && room.desired_state == 1 && room.last_known_state == Some(0));
    if !needs_reconcile {
        return;
    }
    let target = device_id.parse::<u32>().ok();
    if let (Some(target), Ok(mut state)) = (target, inner.lock()) {
        let already_queued = state.queued_commands.iter().chain(state.pending_commands.iter()).any(|item| {
            matches!(item.command, HostCommand::Set { state: 1, target: Some(id) } if id == target)
        });
        if !already_queued {
            state.queued_commands.push(QueuedCommand {
                command: HostCommand::Set {
                    state: 1,
                    target: Some(target),
                },
                log: true,
                msg_id: None,
            });
            let _ = storage.insert_event(
                "reconcile",
                "SET",
                Some(1),
                None,
                None,
                None,
                None,
                Some(device_id),
            );
        }
    }
}

fn take_next_command(inner: &Arc<Mutex<ControllerInner>>) -> Option<QueuedCommand> {
    let mut state = inner.lock().ok()?;
    if state
        .pending_commands
        .iter()
        .any(|item| item.command.target().is_some())
    {
        return state
            .queued_commands
            .iter()
            .position(|item| item.command.target().is_none())
            .map(|index| state.queued_commands.remove(index));
    }
    (!state.queued_commands.is_empty()).then(|| state.queued_commands.remove(0))
}

fn bind_pending_msg_id(inner: &Arc<Mutex<ControllerInner>>, msg_id: Option<u32>) {
    let Some(msg_id) = msg_id else {
        eprintln!("Ignoring remote PENDING without msg_id");
        return;
    };
    let Ok(mut state) = inner.lock() else { return };
    let Some(index) = state
        .pending_commands
        .iter()
        .position(|item| item.command.target().is_some())
    else {
        eprintln!("Ignoring unmatched remote PENDING msg_id={msg_id}");
        return;
    };
    state.pending_commands[index].msg_id = Some(msg_id);
}

fn take_pending(inner: &Arc<Mutex<ControllerInner>>, msg_id: Option<u32>) -> Option<QueuedCommand> {
    let mut state = inner.lock().ok()?;
    if let Some(index) = msg_id.and_then(|id| {
        state
            .pending_commands
            .iter()
            .position(|item| item.msg_id == Some(id))
    }) {
        return Some(state.pending_commands.remove(index));
    }
    let index = msg_id.is_none().then(|| {
        state
            .pending_commands
            .iter()
            .position(|item| item.msg_id.is_none())
    })??;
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
