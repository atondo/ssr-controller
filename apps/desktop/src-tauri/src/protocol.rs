use serde::{Deserialize, Serialize};
use std::fmt;

const MAX_LINE_LENGTH: usize = 256;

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
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Response {
    pub ok: bool,
    pub ssr: u8,
    pub pulse_active: bool,
    pub watchdog_ms: u32,
    pub uptime_ms: u64,
    pub fault: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

pub fn parse_response(line: &str) -> Result<Response, ProtocolError> {
    let response: Response = serde_json::from_str(line)?;
    if response.ssr > 1 {
        return Err(ProtocolError::InvalidSsr(response.ssr));
    }
    if response.watchdog_ms > 60_000 {
        return Err(ProtocolError::InvalidWatchdog(response.watchdog_ms));
    }
    Ok(response)
}

#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub enum HostCommand {
    Ping,
    Status,
    Set { state: u8 },
    Pulse { ms: u32 },
    Watchdog { ms: u32 },
}

impl fmt::Display for HostCommand {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let json = match self {
            Self::Ping => serde_json::json!({"cmd":"PING"}),
            Self::Status => serde_json::json!({"cmd":"STATUS"}),
            Self::Set { state } => serde_json::json!({"cmd":"SET","state":state}),
            Self::Pulse { ms } => serde_json::json!({"cmd":"PULSE","ms":ms}),
            Self::Watchdog { ms } => serde_json::json!({"cmd":"WATCHDOG","ms":ms}),
        };
        write!(formatter, "{json}")
    }
}

impl HostCommand {
    pub fn validate(&self) -> Result<(), ProtocolError> {
        match self {
            Self::Set { state } if *state > 1 => Err(ProtocolError::InvalidState),
            Self::Pulse { ms } if !(1..=600_000).contains(ms) => Err(ProtocolError::InvalidPulse),
            Self::Watchdog { ms } if *ms > 60_000 => Err(ProtocolError::InvalidWatchdogCommand),
            _ => Ok(()),
        }
    }

    pub fn ndjson(&self) -> String {
        format!("{self}\n")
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
