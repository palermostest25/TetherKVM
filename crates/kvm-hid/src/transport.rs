//! Byte transports to a CH9329.

use std::io::{self, Read, Write};
use std::time::Duration;

/// A bidirectional byte link to a HID controller.
pub trait Transport: Send {
    fn write_all(&mut self, data: &[u8]) -> io::Result<()>;
    /// Read whatever is available, waiting up to `timeout`.
    /// Returns `Ok(0)` on timeout.
    fn read(&mut self, buf: &mut [u8], timeout: Duration) -> io::Result<usize>;
    /// Discard any unread input.
    fn clear_input(&mut self) -> io::Result<()>;
    fn set_baud(&mut self, baud: u32) -> io::Result<()>;
    fn baud(&self) -> u32;
    fn name(&self) -> String;
}

pub struct SerialTransport {
    port: Box<dyn serialport::SerialPort>,
    name: String,
    baud: u32,
    timeout: Duration,
}

fn to_io(e: serialport::Error) -> io::Error {
    let kind = match e.kind() {
        serialport::ErrorKind::NoDevice => io::ErrorKind::NotFound,
        serialport::ErrorKind::InvalidInput => io::ErrorKind::InvalidInput,
        serialport::ErrorKind::Io(k) => k,
        serialport::ErrorKind::Unknown => io::ErrorKind::Other,
    };
    io::Error::new(kind, e.description)
}

impl SerialTransport {
    pub fn open(path: &str, baud: u32) -> io::Result<Self> {
        // macOS: /dev/tty.* blocks waiting for carrier detect; use cu.*.
        #[cfg(target_os = "macos")]
        let path_owned = path.replacen("/dev/tty.", "/dev/cu.", 1);
        #[cfg(target_os = "macos")]
        let path = path_owned.as_str();

        let build = |b: u32| {
            serialport::new(path, b)
                .data_bits(serialport::DataBits::Eight)
                .parity(serialport::Parity::None)
                .stop_bits(serialport::StopBits::One)
                .flow_control(serialport::FlowControl::None)
                .timeout(Duration::from_millis(20))
                .open()
        };
        let port = match build(baud) {
            Ok(p) => p,
            // Some CH34x drivers (notably the macOS DriverKit driver) refuse
            // to open directly at a non-default rate but accept a baud change
            // after opening at 9600.
            Err(first) if baud != 9600 => {
                let mut p = build(9600).map_err(|_| to_io(first))?;
                p.set_baud_rate(baud).map_err(to_io)?;
                p
            }
            Err(e) => return Err(to_io(e)),
        };
        let mut t = Self {
            port,
            name: path.to_string(),
            baud,
            timeout: Duration::from_millis(20),
        };
        // Assert DTR/RTS: some adapters only power their level shifter then.
        let _ = t.port.write_data_terminal_ready(true);
        let _ = t.port.write_request_to_send(true);
        let _ = t.clear_input();
        Ok(t)
    }
}

impl Transport for SerialTransport {
    fn write_all(&mut self, data: &[u8]) -> io::Result<()> {
        self.port.write_all(data)?;
        self.port.flush()
    }

    fn read(&mut self, buf: &mut [u8], timeout: Duration) -> io::Result<usize> {
        if timeout != self.timeout {
            self.port
                .set_timeout(timeout.max(Duration::from_millis(1)))
                .map_err(to_io)?;
            self.timeout = timeout;
        }
        match self.port.read(buf) {
            Ok(n) => Ok(n),
            Err(e)
                if e.kind() == io::ErrorKind::TimedOut || e.kind() == io::ErrorKind::WouldBlock =>
            {
                Ok(0)
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => Ok(0),
            Err(e) => Err(e),
        }
    }

    fn clear_input(&mut self) -> io::Result<()> {
        self.port
            .clear(serialport::ClearBuffer::Input)
            .map_err(to_io)
    }

    fn set_baud(&mut self, baud: u32) -> io::Result<()> {
        self.port.set_baud_rate(baud).map_err(to_io)?;
        self.baud = baud;
        let _ = self.clear_input();
        Ok(())
    }

    fn baud(&self) -> u32 {
        self.baud
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}

/// Approximate wire time for `bytes` at `baud` (8N1 = 10 bits per byte).
pub fn wire_time(bytes: usize, baud: u32) -> Duration {
    Duration::from_micros((bytes as u64 * 10 * 1_000_000) / baud.max(1) as u64)
}
