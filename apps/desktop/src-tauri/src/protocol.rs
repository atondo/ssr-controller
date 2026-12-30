use serde::{Deserialize, Deserializer, Serialize};
use std::fmt;

const MAX_LINE_LENGTH: usize = 8192;

#[derive(Debug, thiserror::Error)]
pub enum ProtocolError {
    #[error("malformed controller response: {0}")]
    Json(#[from] serde_json::Error),
    #[error("controller state must be 0 or 1, got {0}")]
    InvalidSsr(u8),
    #[error("watchdog must be 0..60000 ms, got {0}")]
    InvalidWatchdog(u32),
    #[error("serial line exceeds {MAX_LINE_LENGTH} bytes")]
    LineTooLong,
    #[error("serial line is not valid UTF-8")]
    InvalidUtf8,
    #[error("state must be 0 or 1")]
    InvalidState,
    #[error("pulse duration must be 1..600000 ms")]
    InvalidPulse,
    #[error("watchdog must be 0..60000 ms")]
    InvalidWatchdogCommand,
    #[error("target must be greater than zero")]
    InvalidTarget,
    #[error("network key must be exactly 64 hexadecimal characters")]
    InvalidNetworkKey,
    #[error("status interval must be 2000..60000 ms")]
    InvalidStatusInterval,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Response {
    pub ok: bool,
    #[serde(default)]
    pub ssr: Option<u8>,
    #[serde(default)]
    pub pulse_active: Option<bool>,
    #[serde(default)]
    pub watchdog_ms: Option<u32>,
    #[serde(default)]
    pub uptime_ms: Option<u64>,
    #[serde(default)]
    pub fault: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub device_id: Option<u32>,
    #[serde(default)]
    pub target: Option<u32>,
    #[serde(default)]
    pub rssi: Option<i16>,
    #[serde(default)]
    pub hops: Option<u8>,
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub msg_id: Option<u32>,
}

impl Response {
    pub fn ssr_value(&self) -> Option<u8> {
        self.ssr
    }

    pub fn is_pending(&self) -> bool {
        self.action.as_deref() == Some("PENDING")
    }

    pub fn is_timeout(&self) -> bool {
        self.action.as_deref() == Some("TIMEOUT")
    }

    pub fn is_terminal(&self) -> bool {
        matches!(self.action.as_deref(), Some("ACK" | "TIMEOUT"))
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct NodeInfoResponse {
    pub ok: bool,
    #[serde(default)]
    pub role: Option<String>,
}

fn deserialize_optional_number<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer)
}

fn deserialize_zero_or_one<'de, D>(deserializer: D) -> Result<u8, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum State {
        Number(u8),
        Bool(bool),
    }
    Ok(match State::deserialize(deserializer)? {
        State::Number(value) => value,
        State::Bool(value) => u8::from(value),
    })
}

#[derive(Clone, Debug, Deserialize, Serialize, Eq, PartialEq)]
pub struct Node {
    pub device_id: u32,
    #[serde(default)]
    pub online: bool,
    #[serde(default, deserialize_with = "deserialize_zero_or_one")]
    pub ssr: u8,
    #[serde(default, deserialize_with = "deserialize_optional_number")]
    pub hops: Option<u8>,
    #[serde(default, deserialize_with = "deserialize_optional_number")]
    pub rssi: Option<i16>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct NodesResponse {
    pub ok: bool,
    #[serde(default)]
    pub nodes: Vec<Node>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct NodeUpdateEvent {
    pub event: String,
    pub device_id: u32,
    #[serde(default)]
    pub online: bool,
    #[serde(default, deserialize_with = "deserialize_zero_or_one")]
    pub ssr: u8,
    #[serde(default, deserialize_with = "deserialize_optional_number")]
    pub rssi: Option<i16>,
    #[serde(default, deserialize_with = "deserialize_optional_number")]
    pub hops: Option<u8>,
}

pub fn parse_node_update(line: &str) -> Result<NodeUpdateEvent, ProtocolError> {
    let event: NodeUpdateEvent = serde_json::from_str(line)?;
    if event.ssr > 1 {
        return Err(ProtocolError::InvalidSsr(event.ssr));
    }
    Ok(event)
}

pub fn parse_response(line: &str) -> Result<Response, ProtocolError> {
    let response: Response = serde_json::from_str(line)?;
    if response.ssr.is_some_and(|ssr| ssr > 1) {
        return Err(ProtocolError::InvalidSsr(response.ssr.unwrap()));
    }
    if response.watchdog_ms.is_some_and(|ms| ms > 60_000) {
        return Err(ProtocolError::InvalidWatchdog(
            response.watchdog_ms.unwrap(),
        ));
    }
    Ok(response)
}

pub fn parse_nodes_response(line: &str) -> Result<NodesResponse, ProtocolError> {
    let response: NodesResponse = serde_json::from_str(line)?;
    if let Some(node) = response.nodes.iter().find(|node| node.ssr > 1) {
        return Err(ProtocolError::InvalidSsr(node.ssr));
    }
    Ok(response)
}

#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub enum HostCommand {
    Ping {
        target: Option<u32>,
    },
    Status {
        target: Option<u32>,
    },
    Set {
        state: u8,
        target: Option<u32>,
    },
    Pulse {
        ms: u32,
        target: Option<u32>,
    },
    Watchdog {
        ms: u32,
        target: Option<u32>,
    },
    Nodes,
    NodeInfo,
    SetInterval {
        ms: u32,
    },
    Provision {
        role: String,
        device_id: String,
        motel_id: u32,
        channel: u8,
        network_key: String,
    },
}

impl fmt::Display for HostCommand {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let json = match self {
            Self::Ping { target } => command_json("PING", *target, None, None),
            Self::Status { target } => command_json("STATUS", *target, None, None),
            Self::Set { state, target } => {
                command_json("SET", *target, Some(("state", (*state).into())), None)
            }
            Self::Pulse { ms, target } => {
                command_json("PULSE", *target, Some(("ms", (*ms).into())), None)
            }
            Self::Watchdog { ms, target } => {
                command_json("WATCHDOG", *target, Some(("ms", (*ms).into())), None)
            }
            Self::Nodes => serde_json::json!({"cmd":"NODES"}),
            Self::NodeInfo => serde_json::json!({"cmd":"NODE_INFO"}),
            Self::SetInterval { ms } => serde_json::json!({"cmd":"SET_INTERVAL","ms":ms}),
            Self::Provision {
                role,
                device_id,
                motel_id,
                channel,
                network_key,
            } => serde_json::json!({
                "cmd":"PROVISION", "role":role, "device_id":device_id, "motel_id":motel_id,
                "channel":channel, "network_key":network_key
            }),
        };
        write!(formatter, "{json}")
    }
}

fn command_json(
    cmd: &str,
    target: Option<u32>,
    field: Option<(&str, serde_json::Value)>,
    _: Option<()>,
) -> serde_json::Value {
    let mut value = serde_json::json!({"cmd":cmd});
    if let Some(target) = target {
        value["target"] = target.into();
    }
    if let Some((name, field)) = field {
        value[name] = field;
    }
    value
}

impl HostCommand {
    pub fn validate(&self) -> Result<(), ProtocolError> {
        match self {
            Self::Set { state, target } => {
                validate_target(*target)?;
                if *state > 1 {
                    return Err(ProtocolError::InvalidState);
                }
            }
            Self::Pulse { ms, target } => {
                validate_target(*target)?;
                if !(1..=600_000).contains(ms) {
                    return Err(ProtocolError::InvalidPulse);
                }
            }
            Self::Watchdog { ms, target } => {
                validate_target(*target)?;
                if *ms > 60_000 {
                    return Err(ProtocolError::InvalidWatchdogCommand);
                }
            }
            Self::Ping { target } | Self::Status { target } => validate_target(*target)?,
            Self::Provision {
                role,
                device_id,
                motel_id,
                channel,
                network_key,
            } => {
                if !matches!(role.as_str(), "MASTER" | "NODE")
                    || device_id
                        .parse::<u32>()
                        .ok()
                        .filter(|id| *id > 0 && *id <= 0x7fff_ffff)
                        .is_none()
                    || *motel_id == 0
                    || *motel_id > 0x7fff_ffff
                    || !(1..=14).contains(channel)
                    || network_key.len() != 64
                    || !network_key.bytes().all(|byte| byte.is_ascii_hexdigit())
                {
                    return Err(ProtocolError::InvalidNetworkKey);
                }
            }
            Self::Nodes | Self::NodeInfo => {}
            Self::SetInterval { ms } if !(2_000..=60_000).contains(ms) => {
                return Err(ProtocolError::InvalidStatusInterval);
            }
            Self::SetInterval { .. } => {}
        }
        Ok(())
    }

    pub fn target(&self) -> Option<u32> {
        match self {
            Self::Ping { target }
            | Self::Status { target }
            | Self::Set { target, .. }
            | Self::Pulse { target, .. }
            | Self::Watchdog { target, .. } => *target,
            _ => None,
        }
    }

    pub fn ndjson(&self) -> String {
        format!("{self}\n")
    }
}

fn validate_target(target: Option<u32>) -> Result<(), ProtocolError> {
    if target == Some(0) {
        Err(ProtocolError::InvalidTarget)
    } else {
        Ok(())
    }
}

#[derive(Debug)]
pub struct NdjsonParser {
    max_length: usize,
    buffer: Vec<u8>,
    discarding: bool,
    pending_error: bool,
}

impl NdjsonParser {
    pub fn new(max_length: usize) -> Self {
        Self {
            max_length,
            buffer: Vec::new(),
            discarding: false,
            pending_error: false,
        }
    }

    pub fn push(&mut self, bytes: &[u8]) -> Vec<Result<String, ProtocolError>> {
        let mut lines = Vec::new();
        for byte in bytes {
            if *byte == b'\n' {
                if self.discarding {
                    self.discarding = false;
                    self.pending_error = false;
                    self.buffer.clear();
                    continue;
                }
                if self.pending_error {
                    self.pending_error = false;
                    self.buffer.clear();
                    lines.push(Err(ProtocolError::LineTooLong));
                    continue;
                }
                let line = std::str::from_utf8(&self.buffer).map(str::to_owned);
                self.buffer.clear();
                lines.push(line.map_err(|_| ProtocolError::InvalidUtf8));
                continue;
            }
            if *byte == b'\r' || self.discarding {
                continue;
            }
            if self.buffer.len() >= self.max_length {
                self.buffer.clear();
                self.pending_error = true;
                self.discarding = true;
                lines.push(Err(ProtocolError::LineTooLong));
            } else {
                self.buffer.push(*byte);
            }
        }
        lines
    }
}

impl Default for NdjsonParser {
    fn default() -> Self {
        Self::new(MAX_LINE_LENGTH)
    }
}
