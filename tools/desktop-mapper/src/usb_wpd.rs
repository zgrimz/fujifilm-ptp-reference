//! The Windows transport: Windows Portable Devices (WPD), which Windows binds to a camera in PTP
//! mode with its own driver, so nothing has to be installed. PTP operations go through WPD's MTP
//! extension commands, which pass an operation code, its parameters and a data phase to the camera
//! and return its response.
//!
//! The driver opens the PTP session and numbers the transactions itself, so the camera code sends
//! no `OpenSession` or `CloseSession` here ([`TransportKind::opens_sessions`]), and a run records
//! its session mode as `same`. The record holds no WPD measurement yet; how a body answers through
//! this transport is for a Windows run to show.

use windows::Win32::Devices::PortableDevices::{
    IPortableDevice, IPortableDeviceManager, IPortableDevicePropVariantCollection, IPortableDeviceValues,
    PortableDeviceFTM, PortableDeviceManager, PortableDevicePropVariantCollection, PortableDeviceValues,
    WPD_CLIENT_MAJOR_VERSION, WPD_CLIENT_MINOR_VERSION, WPD_CLIENT_NAME, WPD_CLIENT_REVISION,
    WPD_CLIENT_SECURITY_QUALITY_OF_SERVICE, WPD_COMMAND_MTP_EXT_END_DATA_TRANSFER,
    WPD_COMMAND_MTP_EXT_EXECUTE_COMMAND_WITH_DATA_TO_READ, WPD_COMMAND_MTP_EXT_EXECUTE_COMMAND_WITH_DATA_TO_WRITE,
    WPD_COMMAND_MTP_EXT_EXECUTE_COMMAND_WITHOUT_DATA_PHASE, WPD_COMMAND_MTP_EXT_READ_DATA,
    WPD_COMMAND_MTP_EXT_WRITE_DATA, WPD_PROPERTY_COMMON_COMMAND_CATEGORY, WPD_PROPERTY_COMMON_COMMAND_ID,
    WPD_PROPERTY_COMMON_HRESULT, WPD_PROPERTY_MTP_EXT_OPERATION_CODE, WPD_PROPERTY_MTP_EXT_OPERATION_PARAMS,
    WPD_PROPERTY_MTP_EXT_RESPONSE_CODE, WPD_PROPERTY_MTP_EXT_RESPONSE_PARAMS, WPD_PROPERTY_MTP_EXT_TRANSFER_CONTEXT,
    WPD_PROPERTY_MTP_EXT_TRANSFER_DATA, WPD_PROPERTY_MTP_EXT_TRANSFER_NUM_BYTES_READ,
    WPD_PROPERTY_MTP_EXT_TRANSFER_NUM_BYTES_TO_READ, WPD_PROPERTY_MTP_EXT_TRANSFER_NUM_BYTES_TO_WRITE,
    WPD_PROPERTY_MTP_EXT_TRANSFER_TOTAL_DATA_SIZE,
};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Storage::FileSystem::SECURITY_IMPERSONATION;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
};
use windows::Win32::System::Variant::VT_UI4;
use windows::core::{HRESULT, HSTRING, PWSTR};

use crate::ptp::{Reply, Request, ResponseCode};
use crate::transport::{ConnectError, Connector, Transport, TransportError, TransportKind};

/// How much of a data phase one `READ_DATA` asks for.
const READ_CHUNK: u32 = 256 * 1024;
const ERROR_DEVICE_NOT_CONNECTED: HRESULT = HRESULT(0x8007_048F_u32 as i32);
const ERROR_SEM_TIMEOUT: HRESULT = HRESULT(0x8007_0079_u32 as i32);
const ERROR_BUSY: HRESULT = HRESULT(0x8007_00AA_u32 as i32);
const E_ACCESSDENIED: HRESULT = HRESULT(0x8007_0005_u32 as i32);

pub struct WpdConnector;

impl Connector for WpdConnector {
    fn camera_present(&self) -> bool {
        cameras().is_ok_and(|cameras| !cameras.is_empty())
    }

    fn connect(&self) -> Result<Box<dyn Transport>, ConnectError> {
        let mut cameras = cameras()?;
        let id = match cameras.len() {
            0 => return Err(ConnectError::NoCamera),
            1 => cameras.remove(0),
            count => return Err(ConnectError::SeveralCameras(count)),
        };
        let device = open(&id).map_err(|error| match error.code() {
            ERROR_BUSY | E_ACCESSDENIED => ConnectError::InterfaceBusy,
            _ => ConnectError::System(error.message()),
        })?;
        Ok(Box::new(WpdTransport { device }))
    }
}

/// Joins this thread to COM's multithreaded apartment. A thread already in a single-threaded one,
/// as a window's thread is, stays there; WPD works from either.
fn com() {
    // SAFETY: no reserved pointer; a repeated or mismatched initialisation only returns a code.
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
}

/// The Plug and Play ids of the connected devices whose manufacturer is Fujifilm.
fn cameras() -> Result<Vec<HSTRING>, ConnectError> {
    com();
    let system = |error: windows::core::Error| ConnectError::System(error.message());
    // SAFETY: COM is initialised on this thread; the CLSID and interface match.
    let manager: IPortableDeviceManager =
        unsafe { CoCreateInstance(&PortableDeviceManager, None, CLSCTX_INPROC_SERVER) }.map_err(system)?;
    // SAFETY: the manager is live; the counts and buffers below are sized from its own answers, and
    // every string it returns is freed once copied.
    unsafe {
        manager.RefreshDeviceList().map_err(system)?;
        let mut count = 0u32;
        manager.GetDevices(std::ptr::null_mut(), &mut count).map_err(system)?;
        let mut ids = vec![PWSTR::null(); count as usize];
        manager.GetDevices(ids.as_mut_ptr(), &mut count).map_err(system)?;
        let mut cameras = Vec::new();
        for id in ids.into_iter().take(count as usize) {
            let owned = HSTRING::from_wide(id.as_wide());
            CoTaskMemFree(Some(id.0 as *const _));
            if manufacturer(&manager, &owned).is_some_and(|name| name.to_uppercase().contains("FUJIFILM")) {
                cameras.push(owned);
            }
        }
        Ok(cameras)
    }
}

/// # Safety
/// `manager` must be live on a thread with COM initialised.
unsafe fn manufacturer(manager: &IPortableDeviceManager, id: &HSTRING) -> Option<String> {
    let mut length = 0u32;
    // SAFETY: the first call only reports the length; the second fills a buffer of that length.
    unsafe {
        manager.GetDeviceManufacturer(id, PWSTR::null(), &mut length).ok()?;
        let mut name = vec![0u16; length as usize];
        manager.GetDeviceManufacturer(id, PWSTR(name.as_mut_ptr()), &mut length).ok()?;
        Some(String::from_utf16_lossy(&name).trim_end_matches('\0').to_owned())
    }
}

fn open(id: &HSTRING) -> windows::core::Result<IPortableDevice> {
    // SAFETY: COM is initialised by `cameras`, on this thread, before any open.
    unsafe {
        let device: IPortableDevice = CoCreateInstance(&PortableDeviceFTM, None, CLSCTX_INPROC_SERVER)?;
        let client: IPortableDeviceValues = CoCreateInstance(&PortableDeviceValues, None, CLSCTX_INPROC_SERVER)?;
        client.SetStringValue(&WPD_CLIENT_NAME, &HSTRING::from("Settings Mapper"))?;
        client.SetUnsignedIntegerValue(&WPD_CLIENT_MAJOR_VERSION, 0)?;
        client.SetUnsignedIntegerValue(&WPD_CLIENT_MINOR_VERSION, 1)?;
        client.SetUnsignedIntegerValue(&WPD_CLIENT_REVISION, 0)?;
        client.SetUnsignedIntegerValue(&WPD_CLIENT_SECURITY_QUALITY_OF_SERVICE, SECURITY_IMPERSONATION.0)?;
        device.Open(id, &client)?;
        Ok(device)
    }
}

struct WpdTransport {
    device: IPortableDevice,
}

// SAFETY: the device object is `PortableDeviceFTM`, which aggregates COM's free-threaded marshaler,
// so it may be called from any thread; each thread that uses it joins COM first (`com`).
unsafe impl Send for WpdTransport {}

impl Drop for WpdTransport {
    fn drop(&mut self) {
        // SAFETY: the device is live; closing it twice is harmless.
        let _ = unsafe { self.device.Close() };
    }
}

impl Transport for WpdTransport {
    fn kind(&self) -> TransportKind {
        TransportKind::Wpd
    }

    fn transact(&mut self, request: &Request) -> Result<Reply, TransportError> {
        com();
        // SAFETY: the device is open and COM is initialised on this thread.
        let result = unsafe {
            match (&request.data, request.operation.returns_data()) {
                (Some(data), _) => self.with_data_out(request, data),
                (None, true) => self.with_data_in(request),
                (None, false) => self.without_data(request),
            }
        };
        result.map_err(transport_error)
    }
}

impl WpdTransport {
    /// # Safety
    /// The device must be open, on a thread with COM initialised.
    unsafe fn send(
        &self,
        command: PROPERTYKEY,
        fill: impl FnOnce(&IPortableDeviceValues) -> windows::core::Result<()>,
    ) -> windows::core::Result<IPortableDeviceValues> {
        // SAFETY: as the caller guarantees; the parameter object lives for the call.
        unsafe {
            let parameters: IPortableDeviceValues =
                CoCreateInstance(&PortableDeviceValues, None, CLSCTX_INPROC_SERVER)?;
            parameters.SetGuidValue(&WPD_PROPERTY_COMMON_COMMAND_CATEGORY, &command.fmtid)?;
            parameters.SetUnsignedIntegerValue(&WPD_PROPERTY_COMMON_COMMAND_ID, command.pid)?;
            fill(&parameters)?;
            let results = self.device.SendCommand(0, &parameters)?;
            results.GetErrorValue(&WPD_PROPERTY_COMMON_HRESULT)?.ok()?;
            Ok(results)
        }
    }

    /// # Safety
    /// As for `send`.
    unsafe fn operation(
        &self,
        command: PROPERTYKEY,
        request: &Request,
        total: Option<u64>,
    ) -> windows::core::Result<IPortableDeviceValues> {
        // SAFETY: as the caller guarantees.
        unsafe {
            self.send(command, |parameters| {
                parameters
                    .SetUnsignedIntegerValue(&WPD_PROPERTY_MTP_EXT_OPERATION_CODE, request.operation.code().into())?;
                parameters.SetIPortableDevicePropVariantCollectionValue(
                    &WPD_PROPERTY_MTP_EXT_OPERATION_PARAMS,
                    &u32_collection(&request.params)?,
                )?;
                if let Some(total) = total {
                    parameters.SetUnsignedLargeIntegerValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_TOTAL_DATA_SIZE, total)?;
                }
                Ok(())
            })
        }
    }

    /// # Safety
    /// As for `send`.
    unsafe fn without_data(&self, request: &Request) -> windows::core::Result<Reply> {
        // SAFETY: as the caller guarantees.
        unsafe {
            let results = self.operation(WPD_COMMAND_MTP_EXT_EXECUTE_COMMAND_WITHOUT_DATA_PHASE, request, None)?;
            response(&results, None)
        }
    }

    /// # Safety
    /// As for `send`.
    unsafe fn with_data_in(&self, request: &Request) -> windows::core::Result<Reply> {
        // SAFETY: as the caller guarantees; every buffer WPD returns is copied, then freed.
        unsafe {
            let started = self.operation(WPD_COMMAND_MTP_EXT_EXECUTE_COMMAND_WITH_DATA_TO_READ, request, None)?;
            let context = take_string(started.GetStringValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_CONTEXT)?);
            let total = started.GetUnsignedLargeIntegerValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_TOTAL_DATA_SIZE)?;
            let mut data = Vec::with_capacity(usize::try_from(total).unwrap_or(0));
            while (data.len() as u64) < total {
                let wanted = READ_CHUNK.min((total - data.len() as u64) as u32);
                let read = self.send(WPD_COMMAND_MTP_EXT_READ_DATA, |parameters| {
                    parameters.SetStringValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_CONTEXT, &context)?;
                    parameters.SetUnsignedIntegerValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_NUM_BYTES_TO_READ, wanted)?;
                    parameters.SetBufferValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_DATA, &vec![0u8; wanted as usize])
                })?;
                let count = read.GetUnsignedIntegerValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_NUM_BYTES_READ)?;
                let mut buffer = std::ptr::null_mut();
                let mut length = 0u32;
                read.GetBufferValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_DATA, &mut buffer, &mut length)?;
                let bytes = std::slice::from_raw_parts(buffer, count.min(length) as usize);
                data.extend_from_slice(bytes);
                CoTaskMemFree(Some(buffer as *const _));
                if count == 0 {
                    break;
                }
            }
            self.end(&context, Some(data))
        }
    }

    /// # Safety
    /// As for `send`.
    unsafe fn with_data_out(&self, request: &Request, data: &[u8]) -> windows::core::Result<Reply> {
        // SAFETY: as the caller guarantees.
        unsafe {
            let total = Some(data.len() as u64);
            let started = self.operation(WPD_COMMAND_MTP_EXT_EXECUTE_COMMAND_WITH_DATA_TO_WRITE, request, total)?;
            let context = take_string(started.GetStringValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_CONTEXT)?);
            self.send(WPD_COMMAND_MTP_EXT_WRITE_DATA, |parameters| {
                parameters.SetStringValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_CONTEXT, &context)?;
                parameters
                    .SetUnsignedIntegerValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_NUM_BYTES_TO_WRITE, data.len() as u32)?;
                parameters.SetBufferValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_DATA, data)
            })?;
            self.end(&context, None)
        }
    }

    /// # Safety
    /// As for `send`.
    unsafe fn end(&self, context: &HSTRING, data: Option<Vec<u8>>) -> windows::core::Result<Reply> {
        // SAFETY: as the caller guarantees.
        unsafe {
            let ended = self.send(WPD_COMMAND_MTP_EXT_END_DATA_TRANSFER, |parameters| {
                parameters.SetStringValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_CONTEXT, context)
            })?;
            response(&ended, data)
        }
    }
}

/// # Safety
/// `results` must be a live result of a command on a thread with COM initialised.
unsafe fn response(results: &IPortableDeviceValues, data: Option<Vec<u8>>) -> windows::core::Result<Reply> {
    // SAFETY: as the caller guarantees.
    unsafe {
        let code = results.GetUnsignedIntegerValue(&WPD_PROPERTY_MTP_EXT_RESPONSE_CODE)?;
        let params = match results.GetIPortableDevicePropVariantCollectionValue(&WPD_PROPERTY_MTP_EXT_RESPONSE_PARAMS) {
            Ok(collection) => u32s(&collection)?,
            Err(_) => Vec::new(),
        };
        Ok(Reply { code: ResponseCode(code as u16), params, data })
    }
}

/// # Safety
/// COM must be initialised on this thread.
unsafe fn u32_collection(values: &[u32]) -> windows::core::Result<IPortableDevicePropVariantCollection> {
    // SAFETY: each PROPVARIANT is a plain VT_UI4, which the collection copies.
    unsafe {
        let collection: IPortableDevicePropVariantCollection =
            CoCreateInstance(&PortableDevicePropVariantCollection, None, CLSCTX_INPROC_SERVER)?;
        for &value in values {
            let mut variant = PROPVARIANT::default();
            (*variant.Anonymous.Anonymous).vt = VT_UI4;
            (*variant.Anonymous.Anonymous).Anonymous.ulVal = value;
            collection.Add(&variant)?;
        }
        Ok(collection)
    }
}

/// # Safety
/// `collection` must be live on a thread with COM initialised.
unsafe fn u32s(collection: &IPortableDevicePropVariantCollection) -> windows::core::Result<Vec<u32>> {
    // SAFETY: GetAt fills a PROPVARIANT this function owns; only VT_UI4 values are read.
    unsafe {
        // The bindings declare these out-parameters `*const`; the collection writes through them.
        let mut count = 0u32;
        collection.GetCount(&raw mut count)?;
        let mut values = Vec::new();
        for index in 0..count {
            let mut variant = PROPVARIANT::default();
            collection.GetAt(index, &raw mut variant)?;
            if variant.Anonymous.Anonymous.vt == VT_UI4 {
                values.push(variant.Anonymous.Anonymous.Anonymous.ulVal);
            }
        }
        Ok(values)
    }
}

/// Copies a string WPD allocated, and frees it.
///
/// # Safety
/// `text` must be a string WPD returned, not yet freed.
unsafe fn take_string(text: PWSTR) -> HSTRING {
    // SAFETY: as the caller guarantees.
    unsafe {
        let owned = HSTRING::from_wide(text.as_wide());
        CoTaskMemFree(Some(text.0 as *const _));
        owned
    }
}

fn transport_error(error: windows::core::Error) -> TransportError {
    match error.code() {
        ERROR_DEVICE_NOT_CONNECTED => TransportError::Disconnected,
        ERROR_SEM_TIMEOUT => TransportError::TimedOut,
        _ => TransportError::Io(error.message()),
    }
}
