use serde::Serialize;
use std::time::Duration;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionPhase {
    Disconnected,
    Connecting,
    Connected,
    Backoff,
    ManuallyDisconnected,
}

#[derive(Debug)]
pub struct ReconnectState {
    phase: ConnectionPhase,
    failures: usize,
}

impl ReconnectState {
    pub fn new() -> Self {
        Self {
            phase: ConnectionPhase::Disconnected,
            failures: 0,
        }
    }

    pub fn phase(&self) -> ConnectionPhase {
        self.phase
    }

    pub fn explicit_connect(&mut self) {
        self.failures = 0;
        self.phase = ConnectionPhase::Connecting;
    }

    pub fn connected(&mut self) {
        self.failures = 0;
        self.phase = ConnectionPhase::Connected;
    }

    pub fn disconnected(&mut self) {
        if self.phase != ConnectionPhase::ManuallyDisconnected {
            self.phase = ConnectionPhase::Backoff;
        }
    }

    pub fn manual_disconnect(&mut self) {
        self.failures = 0;
        self.phase = ConnectionPhase::ManuallyDisconnected;
    }

    pub fn failure_delay(&mut self) -> Duration {
        if self.phase == ConnectionPhase::ManuallyDisconnected {
            return Duration::ZERO;
        }
        let delay = match self.failures {
            0 => 1,
            1 => 2,
            _ => 5,
        };
        self.failures = self.failures.saturating_add(1);
        Duration::from_secs(delay)
    }
}

pub fn classify_connection_transition(
    from: ConnectionPhase,
    to: ConnectionPhase,
) -> Option<&'static str> {
    if from == ConnectionPhase::Connected && to != ConnectionPhase::Connected {
        return Some("DISCONNECT");
    }
    if to == ConnectionPhase::Connected
        && matches!(
            from,
            ConnectionPhase::Backoff | ConnectionPhase::Disconnected
        )
    {
        return Some("RECONNECT");
    }
    None
}
