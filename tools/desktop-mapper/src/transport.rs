//! The boundary between the camera logic and an operating system's way of reaching a camera.
//!
//! A transport carries one PTP transaction at a time. It works at the level of operations rather
//! than USB containers, so that an API which frames containers itself (Windows Portable Devices)
//! can implement it as well as a raw USB endpoint pair.

use std::fmt;

use crate::ptp::{Reply, Request};

/// The stack a transport goes through, as recorded in a run's output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransportKind {
    /// USB bulk endpoints through macOS's IOKit, by way of the `nusb` crate.
    IoKit,
    /// Windows Portable Devices, through its MTP extension commands. Windows' driver opens the PTP
    /// session and keeps it open while the device is open.
    Wpd,
    /// The simulated camera; no hardware involved.
    Simulated,
}

impl TransportKind {
    pub fn name(self) -> &'static str {
        match self {
            TransportKind::IoKit => "IOKit",
            TransportKind::Wpd => "WPD",
            TransportKind::Simulated => "simulated",
        }
    }

    /// Whether this tool opens and closes the PTP session itself. Under WPD the driver owns it.
    pub fn opens_sessions(self) -> bool {
        self != TransportKind::Wpd
    }

    /// How a run separates property writes from the next download, in `settings_mapper.py`'s
    /// `--session-mode` terms: a new session before each download, or the same one throughout.
    pub fn session_mode(self) -> &'static str {
        if self.opens_sessions() { "session" } else { "same" }
    }
}

/// An open connection to one camera.
pub trait Transport: Send {
    fn kind(&self) -> TransportKind;

    /// Sends `request` and waits for the camera's response, collecting its data phase when the
    /// operation has one. An error means the transaction's outcome is unknown.
    fn transact(&mut self, request: &Request) -> Result<Reply, TransportError>;
}

/// Finds the connected camera and opens a transport to it.
pub trait Connector: Send {
    fn connect(&self) -> Result<Box<dyn Transport>, ConnectError>;

    /// Whether a camera is on the bus, found without opening it.
    fn camera_present(&self) -> bool;

    /// The simulated camera, which the window can set values on by hand.
    fn simulated(&self) -> Option<&crate::fake::SimulatedConnector> {
        None
    }
}

/// Why no transport could be opened.
#[derive(Debug)]
pub enum ConnectError {
    /// No Fujifilm device with a PTP interface is on the bus.
    NoCamera,
    /// More than one is; the tool won't guess which one the user means.
    SeveralCameras(usize),
    /// Another application holds the camera's PTP interface.
    InterfaceBusy,
    /// This build has no transport for the operating system it runs on.
    Unsupported,
    /// The operating system refused for another reason; the text is its own.
    System(String),
}

impl fmt::Display for ConnectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConnectError::NoCamera => f.write_str("No Fujifilm camera was found."),
            ConnectError::SeveralCameras(count) => {
                write!(f, "{count} Fujifilm cameras are connected. Connect only the one you want to survey.")
            }
            ConnectError::InterfaceBusy => f.write_str("Another app is using the camera."),
            ConnectError::Unsupported => f.write_str("This version can't reach cameras on this computer yet."),
            ConnectError::System(text) => write!(f, "The computer couldn't open the camera: {text}"),
        }
    }
}

/// A transaction whose outcome is unknown: the request may or may not have reached the camera.
#[derive(Debug)]
pub enum TransportError {
    /// The camera left the bus.
    Disconnected,
    /// The camera didn't answer in time.
    TimedOut,
    /// The camera answered with something that isn't a well-formed reply to this request.
    Malformed(&'static str),
    /// The USB stack reported another failure; the text is its own.
    Io(String),
}

impl fmt::Display for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TransportError::Disconnected => f.write_str("the camera was disconnected"),
            TransportError::TimedOut => f.write_str("the camera didn't answer in time"),
            TransportError::Malformed(what) => write!(f, "the camera's answer didn't make sense ({what})"),
            TransportError::Io(text) => write!(f, "USB error: {text}"),
        }
    }
}
