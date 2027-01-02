use crate::protocol::{has_report_id, parse_report, REPORT_ID, TYPE_RESPONSE};
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::raw::c_int;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::{Duration, Instant};

const VID: u16 = 0x3837;
const PID: u16 = 0x6011;
const O_NONBLOCK: i32 = 0o4000;
const LOCK_EX: c_int = 2;
const LOCK_NB: c_int = 4;
const LOCK_UN: c_int = 8;

extern "C" {
    fn flock(fd: c_int, operation: c_int) -> c_int;
    fn getuid() -> u32;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    pub path: PathBuf,
    pub vid: u16,
    pub pid: u16,
    pub has_report_55: bool,
    pub descriptor_read: bool,
}

pub struct DeviceLock {
    file: File,
}

impl DeviceLock {
    pub fn acquire() -> Result<Self, String> {
        let directory = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".to_string());
        let path = Path::new(&directory).join(format!("mchosectl-{}.lock", unsafe { getuid() }));
        let file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(&path)
            .map_err(|error| format!("cannot open {}: {error}", path.display()))?;
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if unsafe { flock(file.as_raw_fd(), LOCK_EX | LOCK_NB) } == 0 {
                return Ok(Self { file });
            }
            let error = std::io::Error::last_os_error();
            if error.kind() != std::io::ErrorKind::WouldBlock {
                return Err(format!("cannot lock {}: {error}", path.display()));
            }
            if Instant::now() >= deadline {
                return Err("another process is using the dongle".to_string());
            }
            sleep(Duration::from_millis(50));
        }
    }
}

impl Drop for DeviceLock {
    fn drop(&mut self) {
        unsafe {
            flock(self.file.as_raw_fd(), LOCK_UN);
        }
    }
}

pub struct Device {
    pub info: DeviceInfo,
    file: File,
    debug: bool,
}

impl Device {
    pub fn open(info: DeviceInfo, debug: bool) -> Result<Self, String> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(O_NONBLOCK)
            .open(&info.path)
            .map_err(|error| {
                if error.kind() == std::io::ErrorKind::PermissionDenied {
                    format!(
                        "{}: permission denied; install the udev rule and reconnect the dongle",
                        info.path.display()
                    )
                } else {
                    format!("cannot open {}: {error}", info.path.display())
                }
            })?;
        Ok(Self { info, file, debug })
    }

    fn debug_packet(&self, direction: &str, packet: &[u8]) {
        if self.debug {
            let hex = packet
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<Vec<_>>()
                .join(" ");
            eprintln!("[{}] {direction} {hex}", self.info.path.display());
        }
    }

    fn drain(&mut self) {
        let mut buffer = [0; 256];
        loop {
            match self.file.read(&mut buffer) {
                Ok(0) => break,
                Ok(_) => continue,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(_) => break,
            }
        }
    }

    fn write_packet(&mut self, frame: &[u8]) -> Result<(), String> {
        let mut packet = Vec::with_capacity(frame.len() + 1);
        packet.push(REPORT_ID);
        packet.extend_from_slice(frame);
        self.debug_packet("TX", &packet);
        let deadline = Instant::now() + Duration::from_millis(200);
        let mut written = 0;
        while written < packet.len() {
            match self.file.write(&packet[written..]) {
                Ok(0) => return Err("hidraw write returned zero bytes".to_string()),
                Ok(count) => written += count,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    if Instant::now() >= deadline {
                        return Err("timed out writing to hidraw".to_string());
                    }
                    sleep(Duration::from_millis(5));
                }
                Err(error) => return Err(format!("hidraw write failed: {error}")),
            }
        }
        Ok(())
    }

    fn read_once(&mut self) -> Result<Option<Vec<u8>>, String> {
        let mut buffer = [0; 256];
        match self.file.read(&mut buffer) {
            Ok(0) => Ok(None),
            Ok(count) => {
                let report = buffer[..count].to_vec();
                self.debug_packet("RX", &report);
                if report.first() == Some(&REPORT_ID) {
                    Ok(Some(report))
                } else {
                    Ok(None)
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => Ok(None),
            Err(error) => Err(format!("hidraw read failed: {error}")),
        }
    }

    fn wait_for(
        &mut self,
        cmd: u8,
        prefix: &[u8],
        timeout: Duration,
    ) -> Result<Option<Vec<u8>>, String> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(report) = self.read_once()? {
                if let Some(frame) = parse_report(&report) {
                    if frame.mtype == TYPE_RESPONSE
                        && frame.cmd == cmd
                        && frame.body.starts_with(prefix)
                    {
                        return Ok(Some(frame.body));
                    }
                }
            }
            if Instant::now() >= deadline {
                return Ok(None);
            }
            sleep(Duration::from_millis(5));
        }
    }

    pub fn transact(
        &mut self,
        frame: &[u8],
        cmd: u8,
        prefix: &[u8],
        timeout: Duration,
        retries: usize,
    ) -> Result<Vec<u8>, String> {
        for _ in 0..retries {
            self.drain();
            self.write_packet(frame)?;
            if let Some(body) = self.wait_for(cmd, prefix, timeout)? {
                return Ok(body);
            }
        }
        Err(format!("the dongle did not respond to command 0x{cmd:02x}"))
    }

    pub fn send_frame(&mut self, frame: &[u8]) -> Result<(), String> {
        self.drain();
        self.write_packet(frame)
    }
}

fn info_from_sysfs(name: &str) -> Option<DeviceInfo> {
    let system_path = Path::new("/sys/class/hidraw").join(name).join("device");
    let uevent = std::fs::read_to_string(system_path.join("uevent")).ok()?;
    let id = uevent
        .lines()
        .find_map(|line| line.strip_prefix("HID_ID="))?;
    let mut fields = id.split(':');
    let _bus = fields.next()?;
    let vid = u16::from_str_radix(fields.next()?, 16).ok()?;
    let pid = u16::from_str_radix(fields.next()?, 16).ok()?;
    let descriptor = std::fs::read(system_path.join("report_descriptor")).ok();
    let descriptor_read = descriptor.is_some();
    let has_report_55 = descriptor
        .as_deref()
        .map(|bytes| has_report_id(bytes, REPORT_ID))
        .unwrap_or(false);
    Some(DeviceInfo {
        path: Path::new("/dev").join(name),
        vid,
        pid,
        has_report_55,
        descriptor_read,
    })
}

fn numeric_name(path: &Path) -> Option<(u32, String)> {
    let name = path.file_name()?.to_str()?.to_string();
    let number = name.strip_prefix("hidraw")?.parse::<u32>().ok()?;
    Some((number, name))
}

pub fn list_devices() -> Result<Vec<DeviceInfo>, String> {
    let entries = match std::fs::read_dir("/sys/class/hidraw") {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("cannot inspect /sys/class/hidraw: {error}")),
    };
    let mut names = entries
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| numeric_name(&entry.path()))
        .collect::<Vec<_>>();
    names.sort_by_key(|(number, _)| *number);
    let mut devices = names
        .into_iter()
        .filter_map(|(_, name)| info_from_sysfs(&name))
        .filter(|info| info.vid == VID && info.pid == PID)
        .collect::<Vec<_>>();
    devices.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(devices)
}

pub fn candidates(override_path: Option<&str>) -> Result<Vec<DeviceInfo>, String> {
    if let Some(path) = override_path {
        return Ok(vec![DeviceInfo {
            path: PathBuf::from(path),
            vid: VID,
            pid: PID,
            has_report_55: true,
            descriptor_read: true,
        }]);
    }
    let devices = list_devices()?;
    if devices.is_empty() {
        return Err("MCHOSE V9 Pro 2 dongle (3837:6011) not found".to_string());
    }
    let with_report = devices
        .iter()
        .filter(|info| info.has_report_55)
        .cloned()
        .collect::<Vec<_>>();
    if with_report.is_empty() {
        Ok(devices)
    } else {
        Ok(with_report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeric_names_are_sorted_numerically() {
        let path = Path::new("/sys/class/hidraw/hidraw12");
        assert_eq!(numeric_name(path), Some((12, "hidraw12".to_string())));
        assert!(numeric_name(Path::new("/sys/class/hidraw/other")).is_none());
    }
}
