//! The agent's side of the pipe: accept clients, check who they are, and
//! answer their requests in order, one thread per connection.

use std::io;
#[cfg(windows)]
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
#[cfg(windows)]
use std::time::Duration;

#[cfg(windows)]
use crate::protocol::{decode_request, read_frame, write_message, ErrorCode, Response};
use crate::protocol::{RequestBody, ResponseBody};
use crate::Identity;

/// Maximum concurrent client connections the pipe server will spawn threads for.
#[cfg(windows)]
const MAX_CONNECTIONS: usize = 32;
/// How long a connected client may stall while sending a request frame.
#[cfg(windows)]
const SERVER_READ_TIMEOUT: Duration = Duration::from_secs(30);
/// How long writing a response frame may block before dropping the connection.
#[cfg(windows)]
const SERVER_WRITE_TIMEOUT: Duration = Duration::from_secs(10);

#[cfg(windows)]
struct ConnSlot(Arc<AtomicUsize>);

#[cfg(windows)]
impl ConnSlot {
    fn try_acquire(counter: &Arc<AtomicUsize>) -> Option<Self> {
        let mut cur = counter.load(Ordering::Relaxed);
        loop {
            if cur >= MAX_CONNECTIONS {
                return None;
            }
            match counter.compare_exchange_weak(cur, cur + 1, Ordering::AcqRel, Ordering::Relaxed) {
                Ok(_) => return Some(Self(counter.clone())),
                Err(actual) => cur = actual,
            }
        }
    }
}

#[cfg(windows)]
impl Drop for ConnSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Answers requests. Runs on the connection's thread; may block (a restore
/// takes seconds).
pub trait Handler: Send + Sync + 'static {
    fn handle(&self, request: RequestBody) -> ResponseBody;
}

impl<F> Handler for F
where
    F: Fn(RequestBody) -> ResponseBody + Send + Sync + 'static,
{
    fn handle(&self, request: RequestBody) -> ResponseBody {
        self(request)
    }
}

#[derive(Default)]
struct StopState {
    stopped: bool,
    active: usize,
}

/// Stops a running [`Server`] from another thread.
#[derive(Clone)]
pub struct StopHandle {
    name: String,
    state: Arc<Mutex<StopState>>,
}

impl StopHandle {
    /// Stop taking new work. The server exits once the requests it is
    /// answering have finished; until then it still answers `hello`.
    pub fn stop(&self) {
        let should_wake = {
            let mut s = self.state.lock().unwrap_or_else(|p| p.into_inner());
            let was = s.stopped;
            s.stopped = true;
            !was || s.active == 0
        };
        if should_wake {
            self.wake();
        }
    }

    /// Wake the accept loop with a connection that sends nothing. Retries
    /// briefly in case the accept loop is between `ConnectNamedPipe` and
    /// creating the next instance.
    fn wake(&self) {
        #[cfg(windows)]
        {
            for _ in 0..10 {
                match crate::pipe::open(&self.name, std::time::Duration::from_millis(100)) {
                    Ok(_) => return,
                    Err(crate::pipe::OpenError::NotFound | crate::pipe::OpenError::Busy) => {
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                    Err(_) => return,
                }
            }
        }
    }

    fn is_done(&self) -> bool {
        let s = self.state.lock().unwrap_or_else(|p| p.into_inner());
        s.stopped && s.active == 0
    }

    /// Atomically check `stopped` and count a request as in flight until the
    /// guard is dropped (also when the handler panics). Returns `None` if the
    /// server is already stopping and `allow_when_stopping` is `false`.
    #[cfg(windows)]
    fn try_begin(&self, allow_when_stopping: bool) -> Option<InFlight<'_>> {
        let mut s = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if s.stopped && !allow_when_stopping {
            return None;
        }
        s.active += 1;
        Some(InFlight(self))
    }

    pub fn is_stopped(&self) -> bool {
        self.state.lock().unwrap_or_else(|p| p.into_inner()).stopped
    }
}

#[cfg(windows)]
struct InFlight<'a>(&'a StopHandle);

#[cfg(windows)]
impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        let wake = {
            let mut s = self.0.state.lock().unwrap_or_else(|p| p.into_inner());
            s.active = s.active.saturating_sub(1);
            s.stopped && s.active == 0
        };
        // The last request of a stopping server: let the accept loop see it.
        if wake {
            self.0.wake();
        }
    }
}

pub struct Server {
    #[cfg(windows)]
    listener: crate::pipe::Listener,
    own: Identity,
    own_elevated: bool,
    control: StopHandle,
}

impl Server {
    /// Take the pipe `name`. Fails with `AddrInUse` if it already exists, so
    /// only one agent per user and session can run and nobody can squat it.
    pub fn bind(name: &str) -> io::Result<Self> {
        let own = Identity::current()?;
        #[cfg(windows)]
        {
            let own_elevated = crate::is_elevated()?;
            let listener = crate::pipe::Listener::bind(name, &own, own_elevated)?;
            Ok(Self {
                listener,
                own_elevated,
                own,
                control: StopHandle {
                    name: name.to_owned(),
                    state: Arc::default(),
                },
            })
        }
        #[cfg(not(windows))]
        {
            let _ = (name, own);
            Err(io::ErrorKind::Unsupported.into())
        }
    }

    pub fn stop_handle(&self) -> StopHandle {
        self.control.clone()
    }

    /// Serve until stopped (by [`StopHandle::stop`] or a handler answering
    /// `shutting_down`) and the requests in flight have finished. While
    /// finishing them it keeps the pipe, answers `hello` and turns other
    /// requests away, so a client can tell "stopping" from "gone".
    pub fn run(self, handler: impl Handler) -> io::Result<()> {
        #[cfg(windows)]
        {
            let Server {
                mut listener,
                own,
                own_elevated,
                control,
            } = self;
            let handler: Arc<dyn Handler> = Arc::new(handler);
            let own = Arc::new(own);
            let connections = Arc::new(AtomicUsize::new(0));
            loop {
                if control.is_done() {
                    break;
                }
                let pipe = match listener.accept() {
                    Ok(p) => p,
                    Err(e) => {
                        tracing::warn!("agent pipe: accept failed: {e}");
                        // Never spin on a persistent failure.
                        std::thread::sleep(std::time::Duration::from_millis(50));
                        continue;
                    }
                };
                if control.is_done() {
                    break;
                }
                let Some(slot) = ConnSlot::try_acquire(&connections) else {
                    tracing::warn!(
                        limit = MAX_CONNECTIONS,
                        "agent pipe: dropping connection because concurrency limit was reached"
                    );
                    drop(pipe);
                    continue;
                };
                // Connections are not joined: an idle client holding one open
                // must never keep a stopping agent alive.
                let (handler, own, control) = (handler.clone(), own.clone(), control.clone());
                std::thread::spawn(move || {
                    let _slot = slot;
                    let pipe = crate::pipe::TimedPipe::new(
                        pipe,
                        SERVER_READ_TIMEOUT,
                        SERVER_WRITE_TIMEOUT,
                    );
                    if let Err(e) = serve_connection(pipe, &own, own_elevated, &*handler, &control)
                    {
                        tracing::debug!("agent pipe: connection ended: {e}");
                    }
                });
            }
            // Closing the listener removes the pipe: clients now find no agent.
            drop(listener);
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = handler;
            Err(io::ErrorKind::Unsupported.into())
        }
    }
}

#[cfg(windows)]
fn serve_connection(
    mut pipe: crate::pipe::TimedPipe,
    own: &Identity,
    own_elevated: bool,
    handler: &dyn Handler,
    control: &StopHandle,
) -> io::Result<()> {
    let mut checked = false;
    while let Some(frame) = read_frame(&mut pipe)? {
        // Identify the client once it has written something (impersonation
        // needs that), before acting on anything it sent.
        if !checked {
            let verdict = crate::pipe::client_identity(pipe.as_file())
                .map_err(|e| e.to_string())
                .and_then(|(peer, peer_elevated)| {
                    crate::check_client(own, own_elevated, &peer, peer_elevated)
                        .map_err(|e| e.to_string())
                });
            if let Err(why) = verdict {
                tracing::warn!("agent pipe: denied a client: {why}");
                let id = decode_request(&frame).map(|r| r.id).unwrap_or(0);
                write_message(
                    &mut pipe,
                    &Response::new(id, ResponseBody::error(ErrorCode::Denied, why)),
                )?;
                return Ok(());
            }
            checked = true;
        }
        let response = match decode_request(&frame) {
            // A stopping server finishes what it has but starts nothing new.
            Ok(req) => {
                let allow_when_stopping =
                    matches!(req.body, RequestBody::Hello { .. } | RequestBody::Shutdown);
                match control.try_begin(allow_when_stopping) {
                    Some(_in_flight) => Response::new(req.id, handler.handle(req.body)),
                    None => Response::new(
                        req.id,
                        ResponseBody::error(ErrorCode::ShuttingDown, "the agent is shutting down"),
                    ),
                }
            }
            Err(reply) => *reply,
        };
        let stopping = matches!(response.body, ResponseBody::ShuttingDown);
        write_message(&mut pipe, &response)?;
        if stopping {
            control.stop();
            return Ok(());
        }
    }
    Ok(())
}
