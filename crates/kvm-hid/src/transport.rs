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

/// macOS serial transport using plain POSIX termios (pyserial-style raw
/// mode, `cfsetspeed`). The CH34x DriverKit driver ignores or rejects baud
/// changes made through the `serialport` crate's IOSSIOSPEED path, so rates
/// other than 9600 would never work with it (observed by LinkKVM and in
/// testing). `speed_t` is the literal baud rate on macOS.
#[cfg(target_os = "macos")]
pub struct PosixTransport {
    fd: i32,
    name: String,
    baud: u32,
}

#[cfg(target_os = "macos")]
impl PosixTransport {
    pub fn open(path: &str, baud: u32) -> io::Result<Self> {
        let path = path.replacen("/dev/tty.", "/dev/cu.", 1);
        let c = std::ffi::CString::new(path.clone())
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
        // SAFETY: plain POSIX calls on a file descriptor we own.
        unsafe {
            let fd = libc::open(c.as_ptr(), libc::O_RDWR | libc::O_NOCTTY | libc::O_NONBLOCK);
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            // Exclusive access: other apps (or another session) cannot open it.
            if libc::ioctl(fd, libc::TIOCEXCL as libc::c_ulong) != 0 {
                let e = io::Error::last_os_error();
                libc::close(fd);
                return Err(e);
            }
            let mut t = Self {
                fd,
                name: path,
                baud,
            };
            if let Err(e) = t.configure(baud) {
                libc::close(fd);
                return Err(e);
            }
            // Assert DTR/RTS like pyserial does on open.
            let bits: libc::c_int = libc::TIOCM_DTR | libc::TIOCM_RTS;
            libc::ioctl(fd, libc::TIOCMBIS as libc::c_ulong, &bits);
            libc::tcflush(fd, libc::TCIOFLUSH);
            Ok(t)
        }
    }

    fn configure(&mut self, baud: u32) -> io::Result<()> {
        // SAFETY: termios is plain data; fd is valid.
        unsafe {
            let mut t: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(self.fd, &mut t) != 0 {
                return Err(io::Error::last_os_error());
            }
            t.c_iflag &= !(libc::IXON
                | libc::IXOFF
                | libc::IXANY
                | libc::INLCR
                | libc::IGNCR
                | libc::ICRNL
                | libc::ISTRIP
                | libc::INPCK
                | libc::BRKINT
                | libc::PARMRK);
            t.c_oflag &= !libc::OPOST;
            t.c_cflag &= !(libc::CSIZE | libc::PARENB | libc::CSTOPB | libc::CRTSCTS);
            t.c_cflag |= libc::CS8 | libc::CREAD | libc::CLOCAL;
            t.c_lflag &= !(libc::ICANON
                | libc::ECHO
                | libc::ECHOE
                | libc::ECHONL
                | libc::ISIG
                | libc::IEXTEN);
            t.c_cc[libc::VMIN] = 0;
            t.c_cc[libc::VTIME] = 0;
            if libc::cfsetspeed(&mut t, baud as libc::speed_t) != 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::tcsetattr(self.fd, libc::TCSANOW, &t) != 0 {
                return Err(io::Error::last_os_error());
            }
        }
        self.baud = baud;
        Ok(())
    }
}

#[cfg(target_os = "macos")]
impl Drop for PosixTransport {
    fn drop(&mut self) {
        // SAFETY: closing the descriptor we own.
        unsafe {
            libc::close(self.fd);
        }
    }
}

#[cfg(target_os = "macos")]
impl Transport for PosixTransport {
    fn write_all(&mut self, mut data: &[u8]) -> io::Result<()> {
        while !data.is_empty() {
            // SAFETY: writing from a valid slice.
            let n = unsafe { libc::write(self.fd, data.as_ptr() as *const _, data.len()) };
            if n < 0 {
                let e = io::Error::last_os_error();
                if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::Interrupted {
                    let mut p = libc::pollfd {
                        fd: self.fd,
                        events: libc::POLLOUT,
                        revents: 0,
                    };
                    // SAFETY: valid pollfd.
                    unsafe { libc::poll(&mut p, 1, 100) };
                    continue;
                }
                return Err(e);
            }
            data = &data[n as usize..];
        }
        // SAFETY: valid fd.
        unsafe { libc::tcdrain(self.fd) };
        Ok(())
    }

    fn read(&mut self, buf: &mut [u8], timeout: Duration) -> io::Result<usize> {
        let mut p = libc::pollfd {
            fd: self.fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let ms = timeout.as_millis().min(i32::MAX as u128) as i32;
        // SAFETY: valid pollfd.
        let r = unsafe { libc::poll(&mut p, 1, ms) };
        if r < 0 {
            let e = io::Error::last_os_error();
            return if e.kind() == io::ErrorKind::Interrupted {
                Ok(0)
            } else {
                Err(e)
            };
        }
        if r == 0 {
            return Ok(0);
        }
        if p.revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0
            && p.revents & libc::POLLIN == 0
        {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "serial device disconnected",
            ));
        }
        // SAFETY: reading into a valid buffer.
        let n = unsafe { libc::read(self.fd, buf.as_mut_ptr() as *mut _, buf.len()) };
        if n < 0 {
            let e = io::Error::last_os_error();
            return if e.kind() == io::ErrorKind::WouldBlock
                || e.kind() == io::ErrorKind::Interrupted
            {
                Ok(0)
            } else {
                Err(e)
            };
        }
        if n == 0 {
            // poll said readable but nothing came: the device went away.
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "serial device disconnected",
            ));
        }
        Ok(n as usize)
    }

    fn clear_input(&mut self) -> io::Result<()> {
        // SAFETY: valid fd.
        if unsafe { libc::tcflush(self.fd, libc::TCIFLUSH) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn set_baud(&mut self, baud: u32) -> io::Result<()> {
        self.configure(baud)?;
        self.clear_input()
    }

    fn baud(&self) -> u32 {
        self.baud
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}

/// Open a serial port with the best transport for this platform.
pub fn open_serial(path: &str, baud: u32) -> io::Result<Box<dyn Transport>> {
    #[cfg(target_os = "macos")]
    {
        match PosixTransport::open(path, baud) {
            Ok(t) => return Ok(Box::new(t)),
            Err(e) => log::info!("POSIX open of {path} failed ({e}); trying serialport"),
        }
    }
    Ok(Box::new(SerialTransport::open(path, baud)?))
}
