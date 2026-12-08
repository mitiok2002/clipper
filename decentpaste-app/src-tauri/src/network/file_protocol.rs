//! Direct file-transfer protocol between two paired devices.
//!
//! The sender offers a file, the receiver accepts (telling where to resume), asks to
//! wait (it needs the user's confirmation) or declines. Chunks then travel as separate
//! requests, each acknowledged, so a dropped connection loses at most the chunks in
//! flight. Frames are `[u32 header length][JSON header][raw payload]`, so chunk bytes
//! are not base64-encoded.

use async_trait::async_trait;
use futures::prelude::*;
use libp2p::{request_response::Codec, StreamProtocol};
use serde::{Deserialize, Serialize};

pub const FILE_PROTOCOL: &str = "/clipper/file/1.0.0";

/// Plain bytes per chunk (before encryption).
pub const CHUNK_SIZE: u32 = 1024 * 1024;

/// Largest frame: one encrypted chunk plus its header.
const MAX_FRAME_BYTES: u64 = 2 * 1024 * 1024;
const MAX_HEADER_BYTES: u32 = 64 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum FileRequestHead {
    Offer {
        id: String,
        name: String,
        mime: String,
        size: u64,
        /// SHA-256 (hex) of the whole file.
        sha256: String,
        chunk_size: u32,
        from_device: String,
    },
    /// Payload: the chunk, encrypted with the pair's shared secret.
    Chunk { id: String, index: u64 },
    Cancel { id: String },
}

#[derive(Debug, Clone)]
pub struct FileRequest {
    pub head: FileRequestHead,
    pub payload: Vec<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum FileResponse {
    /// Send chunks starting at `next` (the first chunk the receiver does not have).
    Accept { next: u64 },
    /// Ask again later: the receiver is waiting for the user to accept.
    Wait,
    Decline { reason: String },
    /// Chunk stored.
    Stored,
    /// All chunks arrived and the file checked out; it is saved.
    Complete,
    /// All chunks arrived but the checksum did not match; the receiver dropped them.
    Corrupt,
    /// The receiver knows no such transfer (restarted, timed out): offer it again.
    Unknown,
    /// Reply to Cancel.
    Ok,
}

#[derive(Debug, Clone, Default)]
pub struct FileCodec;

async fn read_frame<T: AsyncRead + Unpin + Send>(io: &mut T) -> std::io::Result<(Vec<u8>, Vec<u8>)> {
    let mut buf = Vec::new();
    io.take(MAX_FRAME_BYTES + 1).read_to_end(&mut buf).await?;
    if buf.len() as u64 > MAX_FRAME_BYTES || buf.len() < 4 {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "bad frame size"));
    }
    let head_len = u32::from_be_bytes([buf[0], buf[1], buf[2], buf[3]]);
    if head_len > MAX_HEADER_BYTES || 4 + head_len as usize > buf.len() {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "bad header size"));
    }
    let payload = buf.split_off(4 + head_len as usize);
    buf.drain(..4);
    Ok((buf, payload))
}

async fn write_frame<T: AsyncWrite + Unpin + Send>(
    io: &mut T,
    head: &[u8],
    payload: &[u8],
) -> std::io::Result<()> {
    io.write_all(&(head.len() as u32).to_be_bytes()).await?;
    io.write_all(head).await?;
    io.write_all(payload).await?;
    io.close().await
}

fn invalid(e: serde_json::Error) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, e)
}

#[async_trait]
impl Codec for FileCodec {
    type Protocol = StreamProtocol;
    type Request = FileRequest;
    type Response = FileResponse;

    async fn read_request<T>(&mut self, _: &Self::Protocol, io: &mut T) -> std::io::Result<FileRequest>
    where
        T: AsyncRead + Unpin + Send,
    {
        let (head, payload) = read_frame(io).await?;
        Ok(FileRequest {
            head: serde_json::from_slice(&head).map_err(invalid)?,
            payload,
        })
    }

    async fn read_response<T>(&mut self, _: &Self::Protocol, io: &mut T) -> std::io::Result<FileResponse>
    where
        T: AsyncRead + Unpin + Send,
    {
        let (head, _) = read_frame(io).await?;
        serde_json::from_slice(&head).map_err(invalid)
    }

    async fn write_request<T>(&mut self, _: &Self::Protocol, io: &mut T, req: FileRequest) -> std::io::Result<()>
    where
        T: AsyncWrite + Unpin + Send,
    {
        let head = serde_json::to_vec(&req.head).map_err(invalid)?;
        write_frame(io, &head, &req.payload).await
    }

    async fn write_response<T>(&mut self, _: &Self::Protocol, io: &mut T, res: FileResponse) -> std::io::Result<()>
    where
        T: AsyncWrite + Unpin + Send,
    {
        let head = serde_json::to_vec(&res).map_err(invalid)?;
        write_frame(io, &head, &[]).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip() {
        futures::executor::block_on(async {
            let mut codec = FileCodec;
            let protocol = StreamProtocol::new(FILE_PROTOCOL);
            let req = FileRequest {
                head: FileRequestHead::Chunk { id: "x".into(), index: 7 },
                payload: vec![1, 2, 3, 0, 255],
            };
            let mut wire = Vec::new();
            codec.write_request(&protocol, &mut futures::io::Cursor::new(&mut wire), req).await.unwrap();
            let back = codec
                .read_request(&protocol, &mut futures::io::Cursor::new(wire))
                .await
                .unwrap();
            assert!(matches!(back.head, FileRequestHead::Chunk { index: 7, .. }));
            assert_eq!(back.payload, vec![1, 2, 3, 0, 255]);

            let mut wire = Vec::new();
            codec
                .write_response(&protocol, &mut futures::io::Cursor::new(&mut wire), FileResponse::Accept { next: 3 })
                .await
                .unwrap();
            let back = codec
                .read_response(&protocol, &mut futures::io::Cursor::new(wire))
                .await
                .unwrap();
            assert_eq!(back, FileResponse::Accept { next: 3 });
        });
    }
}
