//! The keyboard over USB: finding it, and restarting it into its UF2
//! bootloader without the reset button.
//!
//! Local builds carry a small Zephyr module (`module/` in this crate): when
//! the keyboard's USB serial port is set to 1200 baud and then, within a
//! second, to 2400 baud, it reboots into the bootloader. Firmware without
//! the module ignores this; the flash flow then asks for a double-tap of
//! reset instead.
//!
//! Serial ports belong to root and the `dialout` group on most Linux
//! systems. [`install_access_command`] adds a udev rule (with the user's
//! password, through pkexec) that gives the signed-in user this keyboard's
//! port, and keeps ModemManager from probing it.

use std::os::fd::AsRawFd as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use crate::Error;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::{connected, plugged_in};
#[cfg(target_os = "macos")]
pub(crate) use macos::find_ports;

/// How the keyboard shows up on USB. ZMK's defaults: 1d50:615e.
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct UsbIds {
    pub vid: u16,
    pub pid: u16,
    /// The USB product string (CONFIG_USB_DEVICE_PRODUCT, the keyboard's
    /// name), when known. Tells two ZMK keyboards apart.
    pub product: Option<String>,
    /// The build has the restart module (only a half with a USB serial
    /// port gets it: in a split keyboard, the central one).
    pub restartable: bool,
}

impl Default for UsbIds {
    fn default() -> Self {
        UsbIds { vid: 0x1d50, pid: 0x615e, product: None, restartable: false }
    }
}

impl UsbIds {
    /// Read the IDs from a build's `zephyr/.config`. Missing values keep
    /// ZMK's defaults.
    pub fn from_config(text: &str) -> UsbIds {
        let mut ids = UsbIds::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else { continue };
            let hex = || u16::from_str_radix(value.trim().trim_start_matches("0x").trim_start_matches("0X"), 16).ok();
            match key {
                "CONFIG_USB_DEVICE_VID" => ids.vid = hex().unwrap_or(ids.vid),
                "CONFIG_USB_DEVICE_PID" => ids.pid = hex().unwrap_or(ids.pid),
                "CONFIG_USB_DEVICE_PRODUCT" => {
                    let name = value.trim().trim_matches('"');
                    ids.product = (!name.is_empty()).then(|| name.to_string());
                }
                "CONFIG_KEYMAP_STUDIO_USB_RESTART" => ids.restartable = value.trim() == "y",
                _ => {}
            }
        }
        ids
    }

    #[cfg(target_os = "linux")]
    fn matches(&self, device: &Path) -> bool {
        let read = |name: &str| std::fs::read_to_string(device.join(name)).map(|s| s.trim().to_string()).ok();
        let id = |name: &str| read(name).and_then(|v| u16::from_str_radix(&v, 16).ok());
        id("idVendor") == Some(self.vid)
            && id("idProduct") == Some(self.pid)
            && self.product.as_ref().is_none_or(|p| read("product").as_deref() == Some(p.as_str()))
    }
}

/// The keyboard half that holds the USB serial port.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SerialPort {
    pub tty: PathBuf,
    /// This user may open it.
    pub accessible: bool,
}

pub(crate) fn open_serial(tty: &Path) -> std::io::Result<std::fs::File> {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOCTTY | libc::O_NONBLOCK)
        .open(tty)
}

/// The keyboard's serial port, when it is plugged in.
pub fn find_port(ids: &UsbIds) -> Option<SerialPort> {
    find_ports(ids).into_iter().next()
}

#[cfg(target_os = "linux")]
pub(crate) fn find_ports(ids: &UsbIds) -> Vec<SerialPort> {
    let Ok(entries) = std::fs::read_dir("/sys/class/tty") else { return Vec::new() };
    let mut names: Vec<String> = entries
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("ttyACM"))
        .collect();
    names.sort();
    names.into_iter().filter_map(|name| {
        // .../usb1/1-5/1-5:1.0 is the interface; its parent is the device.
        let interface = std::fs::canonicalize(format!("/sys/class/tty/{name}/device")).ok()?;
        let device = interface.parent()?;
        if !ids.matches(device) {
            return None;
        }
        let tty = PathBuf::from("/dev").join(&name);
        let accessible = open_serial(&tty).is_ok();
        Some(SerialPort { tty, accessible })
    }).collect()
}

/// Whether the keyboard (either half) is plugged in over USB.
#[cfg(target_os = "linux")]
pub fn plugged_in(ids: &UsbIds) -> bool {
    let Ok(entries) = std::fs::read_dir("/sys/bus/usb/devices") else { return false };
    entries.flatten().any(|e| ids.matches(&e.path()))
}

/// The names ("Corne") of the plugged-in devices matching `ids`.
#[cfg(target_os = "linux")]
pub fn connected(ids: &UsbIds) -> Vec<String> {
    names_in(Path::new("/sys/bus/usb/devices"), ids)
}

#[cfg(target_os = "linux")]
fn names_in(devices: &Path, ids: &UsbIds) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(devices) else { return Vec::new() };
    let mut names: Vec<String> = entries
        .flatten()
        .filter(|e| ids.matches(&e.path()))
        .map(|e| {
            let product = std::fs::read_to_string(e.path().join("product")).unwrap_or_default();
            match product.trim() {
                "" => "a ZMK keyboard".to_string(),
                name => name.to_string(),
            }
        })
        .collect();
    names.sort();
    names
}

/// Ask the keyboard on `tty` to restart into its bootloader (see the
/// module doc). Returns once the request is sent; the keyboard goes away a
/// moment later, if its firmware has the module.
pub fn restart_to_bootloader(tty: &Path) -> Result<(), Error> {
    let file = open_serial(tty)
        .map_err(|e| Error::new(format!("cannot open {}: {e}", tty.display())))?;
    file.try_lock().map_err(|e| Error::new(format!("{} is busy: {e}", tty.display())))?;
    let fd = file.as_raw_fd();
    let set_speed = |speed: libc::speed_t| -> std::io::Result<()> {
        // SAFETY: fd is open for the life of `file`; termios is plain data.
        unsafe {
            let mut t: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(fd, &mut t) != 0 || libc::cfsetspeed(&mut t, speed) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            if libc::tcsetattr(fd, libc::TCSANOW, &t) != 0 {
                return Err(std::io::Error::last_os_error());
            }
        }
        Ok(())
    };
    set_speed(libc::B1200).map_err(|e| Error::new(format!("cannot set {} to 1200 baud: {e}", tty.display())))?;
    std::thread::sleep(Duration::from_millis(50));
    // The keyboard may already be rebooting by the time this returns.
    let _ = set_speed(libc::B2400);
    Ok(())
}

/// Where [`install_access_command`] puts its udev rule. Numbered below 73
/// so that systemd's `uaccess` tag is seen.
pub const RULE_PATH: &str = "/etc/udev/rules.d/70-zmk-keymap-studio.rules";

/// The udev rule that gives the signed-in user the keyboard's serial port.
pub fn access_rule(ids: &UsbIds) -> String {
    format!(
        "# Added by ALI: lets the signed-in user restart this ZMK keyboard\n\
         # into its bootloader over USB. ModemManager is told to leave the port alone.\n\
         SUBSYSTEM==\"tty\", ATTRS{{idVendor}}==\"{:04x}\", ATTRS{{idProduct}}==\"{:04x}\", \
         TAG+=\"uaccess\", ENV{{ID_MM_DEVICE_IGNORE}}=\"1\"\n",
        ids.vid, ids.pid
    )
}

/// Whether the rule for `ids` is installed already.
pub fn access_installed(ids: &UsbIds) -> bool {
    std::fs::read_to_string(RULE_PATH).is_ok_and(|installed| {
        let current = access_rule(ids);
        installed == current
            || installed == current.replacen("# Added by ALI:", "# Added by ZMK Keymap Studio:", 1)
    })
}

/// The command that installs [`access_rule`] as root (pkexec asks for the
/// password) and applies it to a keyboard that is plugged in already.
/// `rule_file` must hold the rule's text.
pub fn install_access_command(rule_file: &Path) -> Command {
    let mut cmd = Command::new("pkexec");
    cmd.args([
        "/bin/sh",
        "-c",
        &format!(
            "install -m 0644 \"$1\" {RULE_PATH} && udevadm control --reload-rules \
             && udevadm trigger --action=change --subsystem-match=tty"
        ),
        "sh",
    ]);
    cmd.arg(rule_file);
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn plugged_keyboards_are_named() {
        let root = std::env::temp_dir().join(format!("studio-usb-{}", std::process::id()));
        let device = |name: &str, vid: &str, pid: &str, product: &str| {
            let dir = root.join(name);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("idVendor"), vid).unwrap();
            std::fs::write(dir.join("idProduct"), pid).unwrap();
            std::fs::write(dir.join("product"), product).unwrap();
        };
        device("1-1", "1d50\n", "615e\n", "Corne\n");
        device("1-2", "046d\n", "c52b\n", "A mouse\n");
        assert_eq!(names_in(&root, &UsbIds::default()), ["Corne"]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn ids_from_build_config() {
        let ids = UsbIds::from_config(
            "CONFIG_USB_DEVICE_PRODUCT=\"Corne\"\nCONFIG_USB_DEVICE_VID=0x1D50\nCONFIG_USB_DEVICE_PID=0x615F\n\
             CONFIG_KEYMAP_STUDIO_USB_RESTART=y\n",
        );
        assert_eq!(ids, UsbIds { vid: 0x1d50, pid: 0x615f, product: Some("Corne".into()), restartable: true });
        // The right half: no product name.
        assert_eq!(UsbIds::from_config("CONFIG_USB_DEVICE_PRODUCT=\"\"\n").product, None);
    }

    #[test]
    fn rule_matches_the_ids() {
        let rule = access_rule(&UsbIds::default());
        assert!(rule.contains(r#"ATTRS{idVendor}=="1d50", ATTRS{idProduct}=="615e""#));
        assert!(rule.contains(r#"TAG+="uaccess""#));
        let cmd = install_access_command(Path::new("/tmp/r"));
        assert_eq!(cmd.get_program(), "pkexec");
        assert_eq!(cmd.get_args().last().unwrap(), "/tmp/r");
    }

    /// The restart request sets 1200 then 2400 baud. A pseudo-terminal
    /// stands in for the keyboard's port: its last speed is visible.
    #[test]
    fn restart_request_ends_at_2400_baud() {
        unsafe {
            let (mut master, mut slave) = (0, 0);
            let mut name = [0 as libc::c_char; 128];
            assert_eq!(
                libc::openpty(&mut master, &mut slave, name.as_mut_ptr(), std::ptr::null_mut(), std::ptr::null_mut()),
                0
            );
            let path = std::ffi::CStr::from_ptr(name.as_ptr()).to_string_lossy().into_owned();
            restart_to_bootloader(Path::new(&path)).unwrap();
            let mut t: libc::termios = std::mem::zeroed();
            assert_eq!(libc::tcgetattr(slave, &mut t), 0);
            assert_eq!(libc::cfgetospeed(&t), libc::B2400);
            libc::close(slave);
            libc::close(master);
        }
    }
}
