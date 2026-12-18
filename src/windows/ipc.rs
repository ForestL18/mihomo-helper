use super::*;
use std::{
    io::{self, Write},
    sync::{mpsc, Arc},
    thread,
    time::Instant,
};
use windows_sys::Win32::{
    Security::{
        Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW, SECURITY_ATTRIBUTES,
    },
    Storage::FileSystem::*,
    System::{Pipes::*, IO::*},
};

const TIMEOUT: Duration = Duration::from_secs(5);

fn input<T: serde::de::DeserializeOwned>() -> Result<T> {
    Ok(serde_json::from_slice(&line(io::stdin().lock())?)?)
}
pub fn hello() -> Result<Hello> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(input::<Hello>());
    });
    rx.recv_timeout(TIMEOUT)?
}
fn payload(h: &Hello, kind: &str) -> serde_json::Value {
    serde_json::json!({
        "version":VERSION,"type":kind,
        "appId":h.app_id,"helperPid":std::process::id(),
        "core":{"pid":h.core.pid,"stamp":h.core.stamp}
    })
}
pub fn reply(h: &Hello, kind: &str) -> String {
    payload(h, kind).to_string()
}
fn stdout_frame(h: &Hello, kind: &str) -> Vec<u8> {
    let mut value = payload(h, kind);
    value["sessionId"] = h.session_id.clone().into();
    let mut frame = value.to_string().into_bytes();
    frame.push(b'\n');
    frame
}
pub fn send(h: &Hello, kind: &str) -> Result<()> {
    let mut out = io::stdout().lock();
    out.write_all(&stdout_frame(h, kind))?;
    out.flush()?;
    Ok(())
}

// Wake the lifecycle thread without blocking the tray message loop.
pub struct Signal(Arc<OwnedHandle>);
impl Signal {
    fn new() -> Result<Self> {
        Ok(Self(Arc::new(unsafe {
            owned(CreateEventW(null_mut(), 0, 0, null_mut()))?
        })))
    }
    pub fn raw(&self) -> HANDLE {
        self.0.as_raw_handle()
    }
}
pub fn commit() -> Result<(Signal, mpsc::Receiver<Result<Request>>)> {
    let event = Signal::new()?;
    let handle = event.0.clone();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(input::<Request>());
        unsafe {
            SetEvent(handle.as_raw_handle());
        }
    });
    Ok((event, rx))
}

pub struct Control {
    pub signal: Signal,
    pub requests: mpsc::Receiver<Action>,
    pub responses: mpsc::Sender<(String, bool)>,
    pub worker: thread::JoinHandle<()>,
}
pub fn listen(id: &str, session: String, host: PathBuf) -> Result<Control> {
    let pipe = Pipe::new(id)?;
    let signal = Signal::new()?;
    let event = signal.0.clone();
    let (tx, requests) = mpsc::channel();
    let (responses, rx) = mpsc::channel::<(String, bool)>();
    let worker = thread::spawn(move || {
        while pipe.connect().is_ok() {
            let request = pipe.request(&host, &session);
            let mut released = false;
            if let Ok((req, challenge)) = request {
                if tx.send(req.action).is_err() {
                    return;
                }
                unsafe {
                    SetEvent(event.as_raw_handle());
                }
                let Ok((frame, done)) = rx.recv() else { return };
                released = done;
                let _ = pipe.write(&req.response(&session, &challenge, &frame));
                // DisconnectNamedPipe discards unread bytes. Wait for the peer to
                // close, with a deadline so a stalled client cannot pin the server.
                let _ = pipe.read(&mut [0], 1000);
            }
            unsafe {
                DisconnectNamedPipe(pipe.0.as_raw_handle());
            }
            if released {
                return;
            }
        }
        drop(tx);
        unsafe {
            SetEvent(event.as_raw_handle());
        }
    });
    Ok(Control {
        signal,
        requests,
        responses,
        worker,
    })
}

struct Pipe(OwnedHandle);
impl Pipe {
    fn new(id: &str) -> Result<Self> {
        let name = wide(format!(r"\\.\pipe\mihomo-helper-v1-{id}"));
        unsafe {
            let sid = process::user_sid(GetCurrentProcess())?;
            let sddl = wide(format!("D:P(A;;GA;;;{sid})"));
            let mut sa = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as _,
                ..Default::default()
            };
            check(ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                1,
                &mut sa.lpSecurityDescriptor,
                null_mut(),
            ))?;
            let pipe = owned(CreateNamedPipeW(
                name.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
                PIPE_REJECT_REMOTE_CLIENTS | PIPE_TYPE_BYTE | PIPE_READMODE_BYTE,
                1,
                4096,
                4096,
                0,
                &sa,
            ));
            LocalFree(sa.lpSecurityDescriptor);
            Ok(Self(pipe.context("cannot reserve app pipe")?))
        }
    }
    // Each operation owns its OVERLAPPED and buffers until completion, including cancellation.
    fn operation(
        &self,
        ms: u32,
        start: impl FnOnce(HANDLE, *mut OVERLAPPED) -> i32,
    ) -> Result<usize> {
        let h = self.0.as_raw_handle();
        unsafe {
            let event = owned(CreateEventW(null_mut(), 1, 0, null_mut()))?;
            let mut ov = OVERLAPPED {
                hEvent: event.as_raw_handle(),
                ..Default::default()
            };
            if start(h, &mut ov) == 0 {
                let err = GetLastError();
                if err == ERROR_PIPE_CONNECTED && ms == INFINITE {
                    return Ok(0);
                }
                if err != ERROR_IO_PENDING {
                    return Err(io::Error::from_raw_os_error(err as i32).into());
                }
                if WaitForSingleObject(ov.hEvent, ms) != WAIT_OBJECT_0 {
                    CancelIoEx(h, &ov);
                    GetOverlappedResult(h, &ov, &mut 0, 1);
                    bail!("pipe timeout")
                }
            }
            let mut n = 0;
            check(GetOverlappedResult(h, &ov, &mut n, 1))?;
            Ok(n as usize)
        }
    }
    fn connect(&self) -> Result<()> {
        self.operation(INFINITE, |h, ov| unsafe { ConnectNamedPipe(h, ov) })?;
        Ok(())
    }
    fn read(&self, buf: &mut [u8], ms: u32) -> Result<usize> {
        self.operation(ms, |h, ov| unsafe {
            ReadFile(h, buf.as_mut_ptr(), buf.len() as _, null_mut(), ov)
        })
    }
    fn write(&self, buf: &[u8]) -> Result<()> {
        let n = self.operation(1000, |h, ov| unsafe {
            WriteFile(h, buf.as_ptr(), buf.len() as _, null_mut(), ov)
        })?;
        ensure!(n == buf.len(), "short response");
        Ok(())
    }
    fn request(&self, host: &Path, session: &str) -> Result<(ControlRequest, String)> {
        let mut pid = 0;
        unsafe {
            check(GetNamedPipeClientProcessId(
                self.0.as_raw_handle(),
                &mut pid,
            ))?
        }
        let peer = Process::open(pid, 0)?;
        ensure!(peer.path == host, "unexpected host");
        use windows_sys::Win32::Security::Cryptography::{
            BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        };
        let mut random = [0u8; 16];
        ensure!(
            unsafe {
                BCryptGenRandom(
                    null_mut(),
                    random.as_mut_ptr(),
                    16,
                    BCRYPT_USE_SYSTEM_PREFERRED_RNG,
                )
            } == 0,
            "random generation failed"
        );
        let challenge = encode(&random);
        self.write(
            format!(
                "{}\n",
                serde_json::json!({"version":1,"challenge":challenge})
            )
            .as_bytes(),
        )?;
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut bytes = [0; 1024];
        let mut used = 0;
        loop {
            let ms = deadline
                .saturating_duration_since(Instant::now())
                .as_millis() as u32;
            ensure!(ms > 0 && used < bytes.len(), "invalid request length");
            let n = self.read(&mut bytes[used..], ms)?;
            ensure!(n > 0, "short request");
            used += n;
            if bytes[..used].contains(&b'\n') {
                break;
            }
        }
        ensure!(
            bytes[used - 1] == b'\n' && peer.alive(),
            "bad frame or peer"
        );
        let req: ControlRequest = serde_json::from_slice(&bytes[..used])?;
        req.verify(session, &challenge)?;

        Ok((req, challenge))
    }
}
