//! The macOS transport: the camera's PTP interface claimed through IOKit (by way of `nusb`), with
//! PTP framed by [`crate::ptp_usb`].
//!
//! macOS's camera daemon and apps such as Photos can hold the interface; the record's platform
//! notes (`docs/09-platform-notes.md`) collect what's reported about that.

use std::time::Duration;

use nusb::transfer::{Buffer, Bulk, Direction, EndpointType, In, Out, TransferError as UsbTransferError};
use nusb::{Endpoint, MaybeFuture};

use crate::ptp::{Reply, Request};
use crate::ptp_usb::{BulkPipe, PtpOverUsb};
use crate::transport::{ConnectError, Connector, Transport, TransportError, TransportKind};

const FUJIFILM_VENDOR_ID: u16 = 0x04CB;
const STILL_IMAGE_CLASS: u8 = 0x06;
/// The command timeout `bankprobe.py` uses, and fujifilm-ptp-recipes' typical value (record ch. 9).
const TRANSFER_TIMEOUT: Duration = Duration::from_secs(5);
const READ_LENGTH: usize = 64 * 1024;

pub struct IoKitConnector;

fn cameras() -> Result<Vec<nusb::DeviceInfo>, ConnectError> {
    let devices = nusb::list_devices().wait().map_err(|error| ConnectError::System(error.to_string()))?;
    Ok(devices
        .filter(|device| device.vendor_id() == FUJIFILM_VENDOR_ID)
        .filter(|device| device.interfaces().any(|interface| interface.class() == STILL_IMAGE_CLASS))
        .collect())
}

impl Connector for IoKitConnector {
    fn camera_present(&self) -> bool {
        cameras().is_ok_and(|cameras| !cameras.is_empty())
    }

    fn connect(&self) -> Result<Box<dyn Transport>, ConnectError> {
        let mut cameras = cameras()?;
        let camera = match cameras.len() {
            0 => return Err(ConnectError::NoCamera),
            1 => cameras.remove(0),
            count => return Err(ConnectError::SeveralCameras(count)),
        };
        let device = camera.open().wait().map_err(open_error)?;
        let endpoints = ptp_endpoints(&device)?;
        let interface = device.claim_interface(endpoints.interface).wait().map_err(open_error)?;
        let pipe = IoKitPipe {
            bulk_out: interface.endpoint::<Bulk, Out>(endpoints.bulk_out).map_err(open_error)?,
            bulk_in: interface.endpoint::<Bulk, In>(endpoints.bulk_in).map_err(open_error)?,
        };
        Ok(Box::new(IoKitTransport { usb: PtpOverUsb::new(pipe) }))
    }
}

struct PtpEndpoints {
    interface: u8,
    bulk_in: u8,
    bulk_out: u8,
}

fn ptp_endpoints(device: &nusb::Device) -> Result<PtpEndpoints, ConnectError> {
    let configuration = device.active_configuration().map_err(|error| ConnectError::System(error.to_string()))?;
    for setting in configuration.interface_alt_settings() {
        if setting.class() != STILL_IMAGE_CLASS || setting.alternate_setting() != 0 {
            continue;
        }
        let bulk = |direction: Direction| {
            setting
                .endpoints()
                .find(|endpoint| endpoint.transfer_type() == Bulk::TYPE && endpoint.direction() == direction)
                .map(|endpoint| endpoint.address())
        };
        if let (Some(bulk_in), Some(bulk_out)) = (bulk(Direction::In), bulk(Direction::Out)) {
            return Ok(PtpEndpoints { interface: setting.interface_number(), bulk_in, bulk_out });
        }
    }
    Err(ConnectError::System("the camera's PTP interface has no bulk endpoints".into()))
}

fn open_error(error: nusb::Error) -> ConnectError {
    match error.kind() {
        nusb::ErrorKind::Busy => ConnectError::InterfaceBusy,
        nusb::ErrorKind::Disconnected => ConnectError::NoCamera,
        _ => ConnectError::System(error.to_string()),
    }
}

struct IoKitTransport {
    usb: PtpOverUsb<IoKitPipe>,
}

impl Transport for IoKitTransport {
    fn kind(&self) -> TransportKind {
        TransportKind::IoKit
    }

    fn transact(&mut self, request: &Request) -> Result<Reply, TransportError> {
        self.usb.transact(request)
    }
}

struct IoKitPipe {
    bulk_out: Endpoint<Bulk, Out>,
    bulk_in: Endpoint<Bulk, In>,
}

impl BulkPipe for IoKitPipe {
    fn write(&mut self, bytes: &[u8]) -> Result<(), TransportError> {
        let mut buffer = Buffer::new(bytes.len());
        buffer.extend_from_slice(bytes);
        let completion = self.bulk_out.transfer_blocking(buffer, TRANSFER_TIMEOUT);
        completion.status.map_err(transfer_error)?;
        if completion.actual_len != bytes.len() {
            return Err(TransportError::Io(format!("sent {} of {} bytes", completion.actual_len, bytes.len())));
        }
        Ok(())
    }

    fn read(&mut self) -> Result<Vec<u8>, TransportError> {
        let completion = self.bulk_in.transfer_blocking(Buffer::new(READ_LENGTH), TRANSFER_TIMEOUT);
        completion.status.map_err(transfer_error)?;
        let mut bytes = completion.buffer.into_vec();
        bytes.truncate(completion.actual_len);
        Ok(bytes)
    }
}

fn transfer_error(error: UsbTransferError) -> TransportError {
    match error {
        UsbTransferError::Disconnected => TransportError::Disconnected,
        // transfer_blocking cancels a transfer that outlives its timeout.
        UsbTransferError::Cancelled => TransportError::TimedOut,
        other => TransportError::Io(other.to_string()),
    }
}
