//! A desktop companion to `tools/settings_mapper.py`: it talks PTP to a Fujifilm camera over USB
//! and leaves a run folder that the Python tool's `analyze` reads.

pub mod bank;
pub mod body;
pub mod camera;
pub mod fake;
pub mod hand;
pub mod live;
pub mod map;
pub mod plan;
pub mod ptp;
pub mod ptp_usb;
pub mod restore;
pub mod run_folder;
pub mod send;
pub mod serial_hash;
pub mod settings_file;
pub mod survey;
pub mod toning;
pub mod transport;
#[cfg(target_os = "macos")]
pub mod usb_iokit;
#[cfg(windows)]
pub mod usb_wpd;
pub mod withhold;

use transport::{ConnectError, Connector, Transport};

/// The connector for the operating system this build runs on.
pub fn system_connector() -> Box<dyn Connector + Sync> {
    #[cfg(target_os = "macos")]
    return Box::new(usb_iokit::IoKitConnector);
    #[cfg(windows)]
    return Box::new(usb_wpd::WpdConnector);
    #[cfg(not(any(target_os = "macos", windows)))]
    return Box::new(UnsupportedConnector);
}

/// Stands in on systems without a transport yet, so that the window still opens and says so.
pub struct UnsupportedConnector;

impl Connector for UnsupportedConnector {
    fn connect(&self) -> Result<Box<dyn Transport>, ConnectError> {
        Err(ConnectError::Unsupported)
    }

    fn camera_present(&self) -> bool {
        false
    }
}
