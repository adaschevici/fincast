//! The helper's output: a sequence of framed messages.
//!
//! Each message is one type byte, the payload length as a little-endian
//! `u32`, then the payload:
//!
//! | type | payload |
//! |------|---------|
//! | `F`  | JSON `{"sample_rate": 48000, "channels": 2}`; sent before the first audio |
//! | `A`  | audio: interleaved 32-bit float samples, little-endian |
//! | `I`  | a line of text for the log |
//! | `E`  | a line of text saying why the helper gives up |
//! | `X`  | empty: the program being recorded has quit |

use std::io::{ErrorKind, Read};

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

/// No message is larger than this (ten seconds of 8-channel audio at 192 kHz).
const LARGEST_PAYLOAD: u32 = 64 * 1024 * 1024;

/// The shape of the audio that follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Format {
    /// Frames per second.
    pub sample_rate: u32,
    /// Samples per frame.
    pub channels: u16,
}

/// One message from the helper.
#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    /// See [`Format`].
    Format(Format),
    /// Interleaved samples between -1 and 1.
    Audio(Vec<f32>),
    /// Something worth logging.
    Info(String),
    /// The helper gives up for this reason.
    Error(String),
    /// The program being recorded has quit.
    Ended,
}

impl Message {
    /// The message as the helper would write it.
    pub fn encode(&self) -> Vec<u8> {
        let (kind, payload) = match self {
            Message::Format(format) => (
                b'F',
                format!(
                    "{{\"sample_rate\":{},\"channels\":{}}}",
                    format.sample_rate, format.channels
                )
                .into_bytes(),
            ),
            Message::Audio(samples) => (
                b'A',
                samples
                    .iter()
                    .flat_map(|sample| sample.to_le_bytes())
                    .collect(),
            ),
            Message::Info(text) => (b'I', text.clone().into_bytes()),
            Message::Error(text) => (b'E', text.clone().into_bytes()),
            Message::Ended => (b'X', Vec::new()),
        };
        let mut bytes = Vec::with_capacity(payload.len() + 5);
        bytes.push(kind);
        bytes.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&payload);
        bytes
    }
}

/// Reads the next message; `None` when the stream ended between messages.
pub fn read_message(reader: &mut impl Read) -> Result<Option<Message>> {
    let mut header = [0u8; 5];
    match read_fully(reader, &mut header)? {
        0 => return Ok(None),
        5 => {}
        _ => {
            return Err(Error::Protocol(
                "it stopped in the middle of a message".into(),
            ));
        }
    }
    let kind = header[0];
    let length = u32::from_le_bytes([header[1], header[2], header[3], header[4]]);
    if length > LARGEST_PAYLOAD {
        return Err(Error::Protocol(format!(
            "a message of {length} bytes (type {kind:#04x})"
        )));
    }
    let mut payload = vec![0u8; length as usize];
    if read_fully(reader, &mut payload)? != payload.len() {
        return Err(Error::Protocol(
            "it stopped in the middle of a message".into(),
        ));
    }
    let text = |payload: Vec<u8>| String::from_utf8_lossy(&payload).trim().to_owned();
    match kind {
        b'F' => {
            let format: Format = serde_json::from_slice(&payload)
                .map_err(|err| Error::Protocol(format!("an unreadable format message ({err})")))?;
            if format.sample_rate == 0 || format.channels == 0 {
                return Err(Error::Protocol("a format without sound".into()));
            }
            Ok(Some(Message::Format(format)))
        }
        b'A' => {
            let (samples, rest) = payload.as_chunks::<4>();
            if !rest.is_empty() {
                return Err(Error::Protocol("audio that is not whole samples".into()));
            }
            let samples = samples
                .iter()
                .map(|bytes| f32::from_le_bytes(*bytes))
                .collect();
            Ok(Some(Message::Audio(samples)))
        }
        b'I' => Ok(Some(Message::Info(text(payload)))),
        b'E' => Ok(Some(Message::Error(text(payload)))),
        b'X' => Ok(Some(Message::Ended)),
        other => Err(Error::Protocol(format!("message type {other:#04x}"))),
    }
}

/// Fills `buffer` unless the stream ends first; returns how much was read.
fn read_fully(reader: &mut impl Read, buffer: &mut [u8]) -> Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        match reader.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(count) => filled += count,
            Err(err) if err.kind() == ErrorKind::Interrupted => {}
            Err(err) => return Err(Error::io("could not read from the recorder")(err)),
        }
    }
    Ok(filled)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_survive_a_round_trip() {
        let messages = [
            Message::Info("listening to 2 processes".into()),
            Message::Format(Format {
                sample_rate: 48_000,
                channels: 2,
            }),
            Message::Audio(vec![0.0, 0.5, -0.5, 1.0]),
            Message::Audio(Vec::new()),
            Message::Error("no permission".into()),
            Message::Ended,
        ];
        let stream: Vec<u8> = messages.iter().flat_map(Message::encode).collect();
        let mut reader = stream.as_slice();
        for expected in &messages {
            assert_eq!(read_message(&mut reader).unwrap().as_ref(), Some(expected));
        }
        assert_eq!(read_message(&mut reader).unwrap(), None);
    }

    #[test]
    fn broken_streams_are_errors_not_panics() {
        let whole = Message::Audio(vec![0.25; 8]).encode();
        // Cut anywhere inside a message.
        for cut in 1..whole.len() {
            let mut reader = &whole[..cut];
            assert!(read_message(&mut reader).is_err(), "cut at {cut}");
        }
        let mut unknown = &b"Z\x00\x00\x00\x00"[..];
        assert!(read_message(&mut unknown).is_err());
        let mut huge = &b"A\xff\xff\xff\xff"[..];
        assert!(read_message(&mut huge).is_err());
        let mut odd = &b"A\x03\x00\x00\x00abc"[..];
        assert!(read_message(&mut odd).is_err());
        let mut silent = &b"F\x21\x00\x00\x00{\"sample_rate\":0,\"channels\":2}   "[..];
        assert!(read_message(&mut silent).is_err());
    }
}
