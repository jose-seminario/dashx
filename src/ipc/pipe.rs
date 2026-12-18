use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::io::{FromRawHandle, RawHandle};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{ERROR_PIPE_CONNECTED, HWND, LPARAM, WPARAM};
use windows::Win32::Storage::FileSystem::PIPE_ACCESS_DUPLEX;
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE, PIPE_TYPE_BYTE,
    PIPE_WAIT,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::config::model::{AppConfig, Profile};

pub const MAX_IPC_FRAME_BYTES: usize = 2 * 1024 * 1024;
pub const WM_APP_IPC: u32 = 0x8000 + 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum IpcMessage {
    PreviewProfile(Profile),
    CommitConfig(AppConfig),
    SetForceVisible(bool),
    EditorFocused(bool),
    CloseEditor,
}

pub fn pipe_name_for_pid(pid: u32) -> String {
    format!(r"\\.\pipe\dashx-ipc-{pid}")
}

pub fn write_frame<W: Write>(writer: &mut W, msg: &IpcMessage) -> io::Result<()> {
    let payload =
        serde_json::to_vec(msg).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    if payload.len() > MAX_IPC_FRAME_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "IPC frame exceeds max size",
        ));
    }
    let len = (payload.len() as u32).to_le_bytes();
    writer.write_all(&len)?;
    writer.write_all(&payload)?;
    writer.flush()
}

pub fn read_frame<R: Read>(reader: &mut R) -> io::Result<Option<IpcMessage>> {
    let mut len_buf = [0u8; 4];
    match reader.read_exact(&mut len_buf) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = u32::from_le_bytes(len_buf) as usize;
    if len == 0 || len > MAX_IPC_FRAME_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid IPC frame length",
        ));
    }
    let mut payload = vec![0u8; len];
    reader.read_exact(&mut payload)?;
    let msg = serde_json::from_slice(&payload)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    Ok(Some(msg))
}

pub struct PipeServer {
    pub pipe_name: String,
    rx: Receiver<IpcMessage>,
}

impl PipeServer {
    pub fn start(pipe_name: String, wake_hwnd_raw: isize) -> Self {
        let (tx, rx): (Sender<IpcMessage>, Receiver<IpcMessage>) = mpsc::channel();
        let name_clone = pipe_name.clone();

        thread::spawn(move || {
            let wide: Vec<u16> = name_clone.encode_utf16().chain(std::iter::once(0)).collect();
            loop {
                let handle = unsafe {
                    CreateNamedPipeW(
                        PCWSTR(wide.as_ptr()),
                        PIPE_ACCESS_DUPLEX,
                        PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                        1,
                        64 * 1024,
                        64 * 1024,
                        0,
                        None,
                    )
                };
                if handle.is_invalid() {
                    thread::sleep(Duration::from_millis(200));
                    continue;
                }

                let connected = unsafe {
                    match ConnectNamedPipe(handle, None) {
                        Ok(()) => true,
                        Err(e) => e.code() == ERROR_PIPE_CONNECTED.into(),
                    }
                };

                if !connected {
                    unsafe {
                        let _ = DisconnectNamedPipe(handle);
                    }
                    drop(unsafe { File::from_raw_handle(handle.0 as RawHandle) });
                    continue;
                }

                let mut file = unsafe { File::from_raw_handle(handle.0 as RawHandle) };
                while let Ok(Some(msg)) = read_frame(&mut file) {
                    let is_close = matches!(msg, IpcMessage::CloseEditor);
                    let _ = tx.send(msg);
                    unsafe {
                        let _ = PostMessageW(
                            HWND(wake_hwnd_raw as *mut std::ffi::c_void),
                            WM_APP_IPC,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                    if is_close {
                        break;
                    }
                }
                // Ensure editor-focus suppression clears if the client disconnects abruptly
                let _ = tx.send(IpcMessage::EditorFocused(false));
                unsafe {
                    let _ = PostMessageW(
                        HWND(wake_hwnd_raw as *mut std::ffi::c_void),
                        WM_APP_IPC,
                        WPARAM(0),
                        LPARAM(0),
                    );
                    let _ = DisconnectNamedPipe(handle);
                }
                drop(file);
            }
        });

        Self { pipe_name, rx }
    }

    pub fn try_recv(&self) -> Option<IpcMessage> {
        self.rx.try_recv().ok()
    }
}

pub struct PipeClient {
    file: File,
}

impl PipeClient {
    pub fn connect(pipe_name: &str) -> io::Result<Self> {
        let mut last_err = None;
        for _ in 0..20 {
            match OpenOptions::new().read(true).write(true).open(pipe_name) {
                Ok(file) => return Ok(Self { file }),
                Err(e) => {
                    last_err = Some(e);
                    thread::sleep(Duration::from_millis(50));
                }
            }
        }
        Err(last_err.unwrap_or_else(|| io::Error::new(io::ErrorKind::NotFound, "pipe unavailable")))
    }

    pub fn send(&mut self, msg: &IpcMessage) -> io::Result<()> {
        write_frame(&mut self.file, msg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::model::builtin_presets;
    use std::io::Cursor;

    #[test]
    fn ipc_frame_roundtrips_all_message_variants() {
        let profile = builtin_presets().into_iter().next().unwrap();
        let cfg = AppConfig::default();
        let msgs = [
            IpcMessage::PreviewProfile(profile),
            IpcMessage::CommitConfig(cfg),
            IpcMessage::SetForceVisible(true),
            IpcMessage::EditorFocused(false),
            IpcMessage::CloseEditor,
        ];

        let mut buf = Vec::new();
        for m in &msgs {
            write_frame(&mut buf, m).unwrap();
        }
        let mut cursor = Cursor::new(buf);
        for expected in &msgs {
            let got = read_frame(&mut cursor).unwrap().unwrap();
            assert_eq!(&got, expected);
        }
        assert_eq!(read_frame(&mut cursor).unwrap(), None);
    }

    #[test]
    fn ipc_rejects_oversized_frame() {
        let bad_len = ((MAX_IPC_FRAME_BYTES + 1) as u32).to_le_bytes();
        let mut cursor = Cursor::new(bad_len.to_vec());
        let err = read_frame(&mut cursor).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }
}
