//! Byte streams for serial-based adapters (SLCAN, ELM/STN, K-line cables) and port discovery.

use std::{io, time::Duration};

use crate::{Result, TransportError};

/// A bidirectional byte stream. Implemented by real serial ports and by test doubles.
pub trait ByteStream: Send {
    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()>;

    /// Read whatever is available, waiting at most `timeout`. `Ok(0)` means nothing arrived.
    fn read_some(&mut self, buf: &mut [u8], timeout: Duration) -> io::Result<usize>;
}

/// An operating-system serial port (USB CDC devices such as the CANable included).
pub struct SystemSerial {
    port: Box<dyn serialport::SerialPort>,
    timeout: Duration,
}

impl SystemSerial {
    /// Open `path` (e.g. `COM5`, `/dev/ttyACM0`). USB CDC devices ignore the baud rate.
    pub fn open(path: &str) -> Result<Self> {
        let timeout = Duration::from_millis(10);
        let port = serialport::new(path, 115_200).timeout(timeout).open().map_err(|e| TransportError::Io(io::Error::from(e)))?;
        Ok(Self { port, timeout })
    }
}

impl ByteStream for SystemSerial {
    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        io::Write::write_all(&mut self.port, bytes)?;
        io::Write::flush(&mut self.port)
    }

    fn read_some(&mut self, buf: &mut [u8], timeout: Duration) -> io::Result<usize> {
        let timeout = timeout.max(Duration::from_millis(1));
        if timeout != self.timeout {
            self.port.set_timeout(timeout).map_err(io::Error::from)?;
            self.timeout = timeout;
        }
        match io::Read::read(&mut self.port, buf) {
            Ok(n) => Ok(n),
            Err(e) if e.kind() == io::ErrorKind::TimedOut => Ok(0),
            Err(e) => Err(e),
        }
    }
}

/// A serial port found on this machine.
#[derive(Debug, Clone)]
pub struct PortInfo {
    pub name: String,
    /// USB vendor / product ID, when the port is a USB device.
    pub usb_id: Option<(u16, u16)>,
    pub manufacturer: Option<String>,
    pub product: Option<String>,
    pub serial_number: Option<String>,
    /// What the device probably is, from its USB ID.
    pub hint: Option<&'static str>,
}

/// List serial ports, with a guess at what each one is.
pub fn list_ports() -> Result<Vec<PortInfo>> {
    let ports = serialport::available_ports().map_err(|e| TransportError::Io(io::Error::from(e)))?;
    Ok(ports
        .into_iter()
        .map(|p| match p.port_type {
            serialport::SerialPortType::UsbPort(u) => PortInfo {
                name: p.port_name,
                usb_id: Some((u.vid, u.pid)),
                hint: usb_hint(u.vid, u.pid),
                manufacturer: u.manufacturer,
                product: u.product,
                serial_number: u.serial_number,
            },
            _ => PortInfo { name: p.port_name, usb_id: None, manufacturer: None, product: None, serial_number: None, hint: None },
        })
        .collect())
}

/// Known USB IDs. These are recognition hints, not guarantees [I].
pub fn usb_hint(vid: u16, pid: u16) -> Option<&'static str> {
    match (vid, pid) {
        (0x16D0, 0x117E) => Some("CANable (SLCAN firmware) — use slcan:<port>"),
        (0x0483, 0x5740) => Some("STM32 virtual COM port — possibly a CANable clone (SLCAN)"),
        (0x1D50, 0x606F) => Some("candleLight / gs_usb firmware — not a serial adapter; gs_usb support is planned"),
        (0x0403, 0x6001) | (0x0403, 0x6015) => Some("FTDI serial — possibly a K-line cable or OpenPort-style adapter"),
        _ => None,
    }
}
