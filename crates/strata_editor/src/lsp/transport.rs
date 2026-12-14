//! Pure-`std` JSON-RPC 2.0 `Content-Length` stdio transport for Language Servers.
//!
//! Supports both real child-process spawning ([`LspIoTransport::spawn`]) with a non-blocking
//! stderr ring-buffer drain thread, and in-process duplex streams ([`LspIoTransport::from_streams`])
//! for deterministic unit and integration testing.

use std::collections::VecDeque;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use serde_json::Value;

/// Maximum single JSON-RPC message body accepted from a language server (64 MiB).
const MAX_LSP_MESSAGE_BYTES: usize = 64 * 1024 * 1024;
/// Maximum number of stderr lines retained in the diagnostic ring buffer.
const MAX_STDERR_RING_LINES: usize = 128;

/// Encodes and writes a single JSON-RPC payload using LSP `Content-Length` framing.
pub fn write_lsp_message<W: Write>(writer: &mut W, payload: &Value) -> io::Result<()> {
    let body = serde_json::to_vec(payload)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
    write!(writer, "Content-Length: {}\r\n\r\n", body.len())?;
    writer.write_all(&body)?;
    writer.flush()
}

/// Reads and decodes a single LSP `Content-Length`-framed JSON-RPC payload.
///
/// Returns `Ok(None)` on clean EOF before any header bytes are read.
pub fn read_lsp_message<R: BufRead>(reader: &mut R) -> io::Result<Option<Value>> {
    let mut content_length: Option<usize> = None;
    let mut saw_any_header = false;
    let mut line = String::new();

    loop {
        line.clear();
        let n = reader.read_line(&mut line)?;
        if n == 0 {
            if !saw_any_header {
                return Ok(None);
            }
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "Unexpected EOF while reading LSP headers",
            ));
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            if saw_any_header {
                break;
            }
            continue;
        }
        saw_any_header = true;
        if let Some((name, val)) = trimmed.split_once(':') {
            if name.trim().eq_ignore_ascii_case("content-length") {
                let parsed = val.trim().parse::<usize>().map_err(|e| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("Invalid Content-Length header: {e}"),
                    )
                })?;
                content_length = Some(parsed);
            }
        }
    }

    let len = content_length.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "Missing Content-Length header in LSP message",
        )
    })?;
    if len > MAX_LSP_MESSAGE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("LSP message exceeds safety limit ({len} > {MAX_LSP_MESSAGE_BYTES} bytes)"),
        ));
    }

    let mut body = vec![0u8; len];
    reader.read_exact(&mut body)?;
    let val: Value = serde_json::from_slice(&body).map_err(|e| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Invalid JSON in LSP body: {e}"),
        )
    })?;
    Ok(Some(val))
}

/// Owned bidirectional byte transport for an LSP session (child process or in-memory pipe).
pub struct LspIoTransport {
    pub reader: Box<dyn Read + Send>,
    pub writer: Box<dyn Write + Send>,
    child: Option<Child>,
    stderr_lines: Arc<Mutex<VecDeque<String>>>,
    stderr_thread: Option<JoinHandle<()>>,
}

impl LspIoTransport {
    /// Spawns an external language server process over stdio pipes with a background stderr drain.
    pub fn spawn(
        program: &str,
        args: &[String],
        cwd: Option<&Path>,
        env: &[(String, String)],
    ) -> io::Result<Self> {
        let mut cmd = Command::new(program);
        cmd.args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(dir) = cwd {
            cmd.current_dir(dir);
        }
        for (k, v) in env {
            cmd.env(k, v);
        }

        let mut child = cmd.spawn()?;
        let stdin = child.stdin.take().ok_or_else(|| {
            io::Error::new(io::ErrorKind::BrokenPipe, "Failed to capture LSP child stdin")
        })?;
        let stdout = child.stdout.take().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::BrokenPipe,
                "Failed to capture LSP child stdout",
            )
        })?;
        let stderr_lines = Arc::new(Mutex::new(VecDeque::with_capacity(MAX_STDERR_RING_LINES)));
        let stderr_thread = child.stderr.take().and_then(|stderr| {
            let ring = Arc::clone(&stderr_lines);
            thread::Builder::new()
                .name("strata-lsp-stderr".to_string())
                .spawn(move || {
                    let mut br = BufReader::new(stderr);
                    let mut line = String::new();
                    while let Ok(n) = br.read_line(&mut line) {
                        if n == 0 {
                            break;
                        }
                        let trimmed = line.trim_end_matches(['\r', '\n']).to_string();
                        if let Ok(mut guard) = ring.lock() {
                            if guard.len() >= MAX_STDERR_RING_LINES {
                                guard.pop_front();
                            }
                            guard.push_back(trimmed);
                        }
                        line.clear();
                    }
                })
                .ok()
        });

        Ok(Self {
            reader: Box::new(stdout),
            writer: Box::new(stdin),
            child: Some(child),
            stderr_lines,
            stderr_thread,
        })
    }

    /// Creates a transport from arbitrary `Read + Send` and `Write + Send` streams (for tests).
    pub fn from_streams(
        reader: Box<dyn Read + Send>,
        writer: Box<dyn Write + Send>,
    ) -> Self {
        Self {
            reader,
            writer,
            child: None,
            stderr_lines: Arc::new(Mutex::new(VecDeque::new())),
            stderr_thread: None,
        }
    }

    /// Splits out the raw reader, writer, and process/stderr guard handle.
    pub(crate) fn split(self) -> (Box<dyn Read + Send>, Box<dyn Write + Send>, LspProcessGuard) {
        (
            self.reader,
            self.writer,
            LspProcessGuard {
                child: self.child,
                stderr_lines: self.stderr_lines,
                stderr_thread: self.stderr_thread,
            },
        )
    }
}

/// Owns the spawned child process and stderr ring buffer until shutdown.
pub(crate) struct LspProcessGuard {
    child: Option<Child>,
    stderr_lines: Arc<Mutex<VecDeque<String>>>,
    stderr_thread: Option<JoinHandle<()>>,
}

impl LspProcessGuard {
    pub(crate) fn recent_stderr(&self) -> Vec<String> {
        self.stderr_lines
            .lock()
            .map(|g| g.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub(crate) fn terminate(&mut self) {
        if let Some(mut child) = self.child.take() {
            // Give the server a brief chance to exit cleanly after `exit` notification.
            for _ in 0..10 {
                if let Ok(Some(_)) = child.try_wait() {
                    break;
                }
                thread::sleep(std::time::Duration::from_millis(10));
            }
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(handle) = self.stderr_thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for LspProcessGuard {
    fn drop(&mut self) {
        self.terminate();
    }
}
