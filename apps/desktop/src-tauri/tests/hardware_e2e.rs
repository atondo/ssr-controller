use serialport::SerialPort;
use ssr_controller_lib::protocol::{parse_response, HostCommand, NdjsonParser, Response};
use ssr_controller_lib::serial::{open_port, write_command};
use std::env;
use std::io::ErrorKind;
use std::time::{Duration, Instant};

const RESPONSE_TIMEOUT: Duration = Duration::from_secs(2);

struct HardwarePort {
    port: Box<dyn SerialPort>,
}

impl HardwarePort {
    fn open(path: &str) -> Self {
        Self {
            port: open_port(path).unwrap_or_else(|error| panic!("cannot open {path}: {error}")),
        }
    }

    fn command(&mut self, command: &HostCommand) -> Response {
        write_command(self.port.as_mut(), command).expect("write serial command");
        let mut parser = NdjsonParser::new(256);
        let deadline = Instant::now() + RESPONSE_TIMEOUT;
        let mut bytes = [0_u8; 256];

        while Instant::now() < deadline {
            match self.port.read(&mut bytes) {
                Ok(0) => {}
                Ok(count) => {
                    for line in parser.push(&bytes[..count]) {
                        let line = line.expect("valid NDJSON response");
                        let response = parse_response(&line).expect("valid controller response");
                        return response;
                    }
                }
                Err(error)
                    if matches!(error.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) => {}
                Err(error) => panic!("read serial response: {error}"),
            }
        }

        panic!("timed out waiting for response to {command}");
    }

    fn reset_best_effort(&mut self) {
        let _ = write_command(
            self.port.as_mut(),
            &HostCommand::Set {
                state: 0,
                target: None,
            },
        );
        let _ = write_command(
            self.port.as_mut(),
            &HostCommand::Watchdog {
                ms: 0,
                target: None,
            },
        );
        let _ = self.port.flush();
    }
}

impl Drop for HardwarePort {
    fn drop(&mut self) {
        self.reset_best_effort();
    }
}

#[test]
#[ignore = "requires connected ESP32 hardware with AC load disconnected"]
fn exercises_serial_protocol_safely() {
    let path = env::var("SSR_TEST_PORT").unwrap_or_else(|_| "/dev/ttyACM0".to_owned());
    let mut hardware = HardwarePort::open(&path);

    let ping = hardware.command(&HostCommand::Ping { target: None });
    assert!(ping.ok, "PING failed: {}", ping.error.unwrap_or_default());

    let initial = hardware.command(&HostCommand::Status { target: None });
    assert!(initial.ok, "initial STATUS failed");

    let set_off = hardware.command(&HostCommand::Set {
        state: 0,
        target: None,
    });
    assert!(
        set_off.ok && set_off.ssr == Some(0),
        "SET 0 did not turn SSR off"
    );

    let set_on = hardware.command(&HostCommand::Set {
        state: 1,
        target: None,
    });
    assert!(
        set_on.ok && set_on.ssr == Some(1),
        "SET 1 did not turn SSR on"
    );

    let set_off = hardware.command(&HostCommand::Set {
        state: 0,
        target: None,
    });
    assert!(
        set_off.ok && set_off.ssr == Some(0),
        "SET 0 did not reset SSR"
    );

    let pulse = hardware.command(&HostCommand::Pulse {
        ms: 100,
        target: None,
    });
    assert!(pulse.ok, "PULSE 100 failed");
    std::thread::sleep(Duration::from_millis(150));
    let after_pulse = hardware.command(&HostCommand::Status { target: None });
    assert!(
        after_pulse.pulse_active == Some(false) && after_pulse.ssr == Some(0),
        "pulse did not end safely"
    );

    let watchdog = hardware.command(&HostCommand::Watchdog {
        ms: 500,
        target: None,
    });
    assert!(
        watchdog.ok && watchdog.watchdog_ms == Some(500),
        "WATCHDOG 500 failed"
    );
    let watchdog_on = hardware.command(&HostCommand::Set {
        state: 1,
        target: None,
    });
    assert!(
        watchdog_on.ok && watchdog_on.ssr == Some(1),
        "SET 1 with watchdog failed"
    );
    std::thread::sleep(Duration::from_millis(700));
    let watchdog_timeout = hardware.command(&HostCommand::Status { target: None });
    assert!(
        watchdog_timeout.ssr == Some(0),
        "watchdog did not shut SSR off: {:?}",
        watchdog_timeout.fault
    );

    let reset = hardware.command(&HostCommand::Set {
        state: 0,
        target: None,
    });
    assert!(reset.ok && reset.ssr == Some(0), "final SSR reset failed");
    let watchdog_off = hardware.command(&HostCommand::Watchdog {
        ms: 0,
        target: None,
    });
    assert!(
        watchdog_off.ok && watchdog_off.watchdog_ms == Some(0),
        "final watchdog reset failed"
    );
}
