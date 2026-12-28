//! PTP's USB framing: containers and transaction IDs over a pair of bulk endpoints, as the record's
//! chapter 1 (`docs/01-transport.md#ptp-framing`) gives them. The transaction-ID rules follow
//! `tools/bankprobe.py`, which the X-T50 accepts.

use crate::ptp::{Operation, Reply, Request, ResponseCode};
use crate::transport::TransportError;

const HEADER_LENGTH: usize = 12;
const MOST_RESPONSE_PARAMETERS: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ContainerType {
    Command = 1,
    Data = 2,
    Response = 3,
}

/// Bulk transfers to and from the camera's PTP interface.
pub trait BulkPipe: Send {
    fn write(&mut self, bytes: &[u8]) -> Result<(), TransportError>;
    /// Returns the bytes of one completed IN transfer, which may hold part of a container or more
    /// than one.
    fn read(&mut self) -> Result<Vec<u8>, TransportError>;
}

/// Runs PTP transactions over a [`BulkPipe`].
pub struct PtpOverUsb<P: BulkPipe> {
    pipe: P,
    session_open: bool,
    next_transaction_id: u32,
    pending: Vec<u8>,
}

impl<P: BulkPipe> PtpOverUsb<P> {
    pub fn new(pipe: P) -> PtpOverUsb<P> {
        PtpOverUsb { pipe, session_open: false, next_transaction_id: 0, pending: Vec::new() }
    }

    pub fn transact(&mut self, request: &Request) -> Result<Reply, TransportError> {
        if request.params.len() > MOST_RESPONSE_PARAMETERS {
            return Err(TransportError::Malformed("a request carries at most five parameters"));
        }
        let transaction_id = self.transaction_id_for(request.operation);
        let code = request.operation.code();
        let params: Vec<u8> = request.params.iter().flat_map(|param| param.to_le_bytes()).collect();
        self.pipe.write(&container(ContainerType::Command, code, transaction_id, &params))?;
        if let Some(data) = &request.data {
            self.pipe.write(&container(ContainerType::Data, code, transaction_id, data))?;
        }

        let mut next = self.read_container()?;
        let mut data = None;
        if next.container_type == ContainerType::Data as u16 {
            if next.transaction_id != transaction_id || next.code != code {
                return Err(TransportError::Malformed("data phase for another transaction"));
            }
            data = Some(next.payload);
            next = self.read_container()?;
        }
        if next.container_type != ContainerType::Response as u16 {
            return Err(TransportError::Malformed("expected a response container"));
        }
        if next.transaction_id != transaction_id {
            return Err(TransportError::Malformed("response for another transaction"));
        }
        if next.payload.len() % 4 != 0 || next.payload.len() > 4 * MOST_RESPONSE_PARAMETERS {
            return Err(TransportError::Malformed("response parameters"));
        }
        let reply = Reply {
            code: ResponseCode(next.code),
            params: next.payload.as_chunks::<4>().0.iter().map(|bytes| u32::from_le_bytes(*bytes)).collect(),
            data,
        };
        self.note_session_state(request.operation, reply.code);
        Ok(reply)
    }

    /// OpenSession carries transaction ID 0 (ISO 15740), and so does anything sent outside a
    /// session; inside one, IDs count up from 1.
    fn transaction_id_for(&mut self, operation: Operation) -> u32 {
        if operation == Operation::OpenSession || !self.session_open {
            return 0;
        }
        let id = self.next_transaction_id;
        self.next_transaction_id += 1;
        id
    }

    /// A session the camera says is already open is treated as ours, so that the CloseSession sent
    /// to clear it carries the next ID, as `bankprobe.py` sends it.
    fn note_session_state(&mut self, operation: Operation, code: ResponseCode) {
        match operation {
            Operation::OpenSession if code == ResponseCode::OK || code == ResponseCode::SESSION_ALREADY_OPEN => {
                self.session_open = true;
                self.next_transaction_id = 1;
            }
            Operation::CloseSession => self.session_open = false,
            _ => {}
        }
    }

    fn read_container(&mut self) -> Result<Container, TransportError> {
        while self.pending.len() < HEADER_LENGTH {
            let bytes = self.pipe.read()?;
            self.pending.extend(bytes);
        }
        let length = u32::from_le_bytes(self.pending[0..4].try_into().expect("four bytes")) as usize;
        if length < HEADER_LENGTH {
            return Err(TransportError::Malformed("container shorter than its header"));
        }
        while self.pending.len() < length {
            let bytes = self.pipe.read()?;
            self.pending.extend(bytes);
        }
        let rest = self.pending.split_off(length);
        let bytes = std::mem::replace(&mut self.pending, rest);
        Ok(Container {
            container_type: u16::from_le_bytes([bytes[4], bytes[5]]),
            code: u16::from_le_bytes([bytes[6], bytes[7]]),
            transaction_id: u32::from_le_bytes(bytes[8..12].try_into().expect("four bytes")),
            payload: bytes[HEADER_LENGTH..].to_vec(),
        })
    }
}

struct Container {
    container_type: u16,
    code: u16,
    transaction_id: u32,
    payload: Vec<u8>,
}

fn container(container_type: ContainerType, code: u16, transaction_id: u32, payload: &[u8]) -> Vec<u8> {
    let length = u32::try_from(HEADER_LENGTH + payload.len()).expect("containers this tool sends are small");
    let mut out = Vec::with_capacity(HEADER_LENGTH + payload.len());
    out.extend(length.to_le_bytes());
    out.extend((container_type as u16).to_le_bytes());
    out.extend(code.to_le_bytes());
    out.extend(transaction_id.to_le_bytes());
    out.extend(payload);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    /// Records what was written and replays queued IN transfers.
    #[derive(Default)]
    struct ScriptedPipe {
        written: Vec<Vec<u8>>,
        reads: VecDeque<Vec<u8>>,
    }

    impl BulkPipe for ScriptedPipe {
        fn write(&mut self, bytes: &[u8]) -> Result<(), TransportError> {
            self.written.push(bytes.to_vec());
            Ok(())
        }

        fn read(&mut self) -> Result<Vec<u8>, TransportError> {
            self.reads.pop_front().ok_or(TransportError::TimedOut)
        }
    }

    fn response(code: u16, transaction_id: u32) -> Vec<u8> {
        container(ContainerType::Response, code, transaction_id, &[])
    }

    fn written_transaction_id(bytes: &[u8]) -> u32 {
        u32::from_le_bytes(bytes[8..12].try_into().unwrap())
    }

    #[test]
    fn frames_a_command_with_its_parameters() {
        let mut usb = PtpOverUsb::new(ScriptedPipe::default());
        usb.pipe.reads.push_back(response(0x2001, 0));
        usb.transact(&Request::new(Operation::OpenSession, &[1])).unwrap();
        assert_eq!(usb.pipe.written[0], vec![16, 0, 0, 0, 1, 0, 0x02, 0x10, 0, 0, 0, 0, 1, 0, 0, 0]);
    }

    #[test]
    fn sends_a_write_as_a_command_then_a_data_phase_with_the_same_id() {
        let mut usb = PtpOverUsb::new(ScriptedPipe::default());
        usb.pipe.reads.extend([response(0x2001, 0), response(0x2001, 1)]);
        usb.transact(&Request::new(Operation::OpenSession, &[1])).unwrap();
        usb.transact(&Request::set_property(0xD192, &[0x0B, 0x00])).unwrap();
        assert_eq!(usb.pipe.written[1], vec![16, 0, 0, 0, 1, 0, 0x16, 0x10, 1, 0, 0, 0, 0x92, 0xD1, 0, 0]);
        assert_eq!(usb.pipe.written[2], vec![14, 0, 0, 0, 2, 0, 0x16, 0x10, 1, 0, 0, 0, 0x0B, 0x00]);
    }

    #[test]
    fn collects_a_data_phase_split_across_transfers() {
        let mut usb = PtpOverUsb::new(ScriptedPipe::default());
        let payload: Vec<u8> = (0..=255).cycle().take(1000).collect();
        let mut stream = container(ContainerType::Data, 0x1009, 0, &payload);
        stream.extend(response(0x2001, 0));
        for chunk in stream.chunks(300) {
            usb.pipe.reads.push_back(chunk.to_vec());
        }
        let reply = usb.transact(&Request::new(Operation::GetObject, &[0])).unwrap();
        assert_eq!(reply.code, ResponseCode::OK);
        assert_eq!(reply.data, Some(payload));
    }

    #[test]
    fn numbers_transactions_from_one_inside_a_session_and_zero_outside() {
        let mut usb = PtpOverUsb::new(ScriptedPipe::default());
        for transaction_id in [0, 0, 1, 2, 0] {
            usb.pipe.reads.push_back(response(0x2001, transaction_id));
        }
        usb.transact(&Request::new(Operation::GetDeviceInfo, &[])).unwrap();
        usb.transact(&Request::new(Operation::OpenSession, &[1])).unwrap();
        usb.transact(&Request::new(Operation::GetObjectInfo, &[0])).unwrap();
        usb.transact(&Request::new(Operation::CloseSession, &[])).unwrap();
        usb.transact(&Request::new(Operation::GetDeviceInfo, &[])).unwrap();
        let ids: Vec<u32> = usb.pipe.written.iter().map(|bytes| written_transaction_id(bytes)).collect();
        assert_eq!(ids, vec![0, 0, 1, 2, 0]);
    }

    #[test]
    fn closes_a_session_left_open_with_the_next_id() {
        let mut usb = PtpOverUsb::new(ScriptedPipe::default());
        usb.pipe.reads.extend([response(0x201E, 0), response(0x2001, 1)]);
        usb.transact(&Request::new(Operation::OpenSession, &[1])).unwrap();
        usb.transact(&Request::new(Operation::CloseSession, &[])).unwrap();
        assert_eq!(written_transaction_id(&usb.pipe.written[1]), 1);
    }

    #[test]
    fn refuses_a_response_for_another_transaction() {
        let mut usb = PtpOverUsb::new(ScriptedPipe::default());
        usb.pipe.reads.push_back(response(0x2001, 7));
        let error = usb.transact(&Request::new(Operation::GetDeviceInfo, &[])).unwrap_err();
        assert!(matches!(error, TransportError::Malformed("response for another transaction")));
    }

    #[test]
    fn refuses_a_data_phase_for_another_operation() {
        let mut usb = PtpOverUsb::new(ScriptedPipe::default());
        usb.pipe.reads.push_back(container(ContainerType::Data, 0x1008, 0, &[0; 4]));
        let error = usb.transact(&Request::new(Operation::GetObject, &[0])).unwrap_err();
        assert!(matches!(error, TransportError::Malformed("data phase for another transaction")));
    }

    #[test]
    fn keeps_bytes_that_arrive_after_a_container() {
        let mut usb = PtpOverUsb::new(ScriptedPipe::default());
        let mut both = response(0x2001, 0);
        both.extend(response(0x2001, 1));
        usb.pipe.reads.push_back(both);
        usb.transact(&Request::new(Operation::OpenSession, &[1])).unwrap();
        let reply = usb.transact(&Request::new(Operation::GetObjectInfo, &[0])).unwrap();
        assert_eq!(reply.code, ResponseCode::OK);
    }
}
