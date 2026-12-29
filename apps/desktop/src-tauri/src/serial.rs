use crate::protocol::HostCommand;
use serde::Serialize;
use serialport::{SerialPort, SerialPortInfo, SerialPortType};
use std::io;
use std::time::Duration;

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct PortCandidate {
    pub name: String,
    pub serial_number: Option<String>,
    pub vendor_id: u16,
    pub product_id: u16,
}

impl PortCandidate {
    pub fn new(
        name: impl Into<String>,
        serial_number: Option<&str>,
        vendor_id: u16,
        product_id: u16,
    ) -> Self {
        Self {
            name: name.into(),
            serial_number: serial_number.map(str::to_owned),
            vendor_id,
            product_id,
        }
    }
}

impl From<SerialPortInfo> for PortCandidate {
    fn from(port: SerialPortInfo) -> Self {
        let (vendor_id, product_id, serial_number) = match port.port_type {
            SerialPortType::UsbPort(usb) => (usb.vid, usb.pid, usb.serial_number),
            _ => (0, 0, None),
        };
        Self {
            name: port.port_name,
            serial_number,
            vendor_id,
            product_id,
        }
    }
}

pub fn rank_ports(
    mut ports: Vec<PortCandidate>,
    last_port: Option<&str>,
    serial_number: Option<&str>,
) -> Vec<PortCandidate> {
    ports.sort_by_key(|port| {
        if last_port == Some(port.name.as_str()) {
            0
        } else if serial_number.is_some() && serial_number == port.serial_number.as_deref() {
            1
        } else if port.vendor_id == 0x303a && port.product_id == 0x1001 {
            2
        } else if port.vendor_id == 0x303a {
            3
        } else {
            4
        }
    });
    ports
}

pub fn available_ports(
    last_port: Option<&str>,
    serial_number: Option<&str>,
) -> Result<Vec<PortCandidate>, serialport::Error> {
    let ports = serialport::available_ports()?
        .into_iter()
        .map(PortCandidate::from)
        .collect();
    Ok(rank_ports(ports, last_port, serial_number))
}

pub fn open_port(path: &str) -> Result<Box<dyn SerialPort>, SerialOpenError> {
    serialport::new(path, 115_200)
        .timeout(Duration::from_millis(50))
        .open_native()
        .map(|port| Box::new(port) as Box<dyn SerialPort>)
        .map_err(|error| classify_open_error(path, error))
}

pub fn write_command(port: &mut dyn SerialPort, command: &HostCommand) -> Result<(), io::Error> {
    command
        .validate()
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
    port.write_all(command.ndjson().as_bytes())?;
    port.flush()
}

#[derive(Debug, thiserror::Error)]
pub enum SerialOpenError {
    #[error("Serial port {port} is busy. Close the uploader or monitor using it, then reconnect.")]
    Busy { port: String },
    #[error("Permission denied opening serial port {port}. Check serial-device group permissions, then reconnect.")]
    PermissionDenied { port: String },
    #[error("Could not open serial port {port}: {message}")]
    Other { port: String, message: String },
}

fn classify_open_error(port: &str, error: serialport::Error) -> SerialOpenError {
    let detail = error.to_string();
    let lower = detail.to_ascii_lowercase();
    if lower.contains("permission denied") || lower.contains("access denied") {
        SerialOpenError::PermissionDenied {
            port: port.to_owned(),
        }
    } else if lower.contains("busy")
        || lower.contains("resource temporarily unavailable")
        || lower.contains("device or resource busy")
    {
        SerialOpenError::Busy {
            port: port.to_owned(),
        }
    } else {
        SerialOpenError::Other {
            port: port.to_owned(),
            message: detail,
        }
    }
}
