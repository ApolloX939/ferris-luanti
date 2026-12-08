//! The native part of the `ferris_luanti` Python package: a
//! [`Worker`](ferris_luanti_bindings::Worker), with JSON as text at the
//! boundary. The package's Python code is what a program uses.
//!
//! Nothing here holds Python's lock while it waits, and every wait looks for
//! signals, so that Ctrl+C works.

use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use ferris_luanti_bindings::{Failure, Login, Next, Request, Worker};
use pyo3::create_exception;
use pyo3::exceptions::PyException;
use pyo3::prelude::*;
use serde_json::Value;

create_exception!(
    _native,
    NativeError,
    PyException,
    "A failure, as the JSON of its message and what to match on."
);

/// How often a wait looks for signals.
const SLICE: Duration = Duration::from_millis(100);

fn invalid(why: impl ToString) -> Failure {
    Failure::Invalid(why.to_string())
}

fn raise(failure: &Failure) -> PyErr {
    NativeError::new_err(failure.to_json().to_string())
}

/// Whether it went well, and the answer or the failure as JSON.
fn pack(answer: Result<Value, Failure>) -> (bool, String) {
    match answer {
        Ok(value) => (true, value.to_string()),
        Err(failure) => (false, failure.to_json().to_string()),
    }
}

fn parse(request: &str) -> Result<Request, Failure> {
    serde_json::from_str(request).map_err(invalid)
}

/// Waits for what another thread is to send.
fn wait<T: Send>(py: Python<'_>, mut from: Receiver<T>) -> PyResult<T> {
    loop {
        let (got, receiver) = py.detach(move || (from.recv_timeout(SLICE), from));
        from = receiver;
        match got {
            Ok(value) => return Ok(value),
            Err(RecvTimeoutError::Timeout) => py.check_signals()?,
            Err(RecvTimeoutError::Disconnected) => return Err(raise(&Failure::Closed)),
        }
    }
}

/// One client on its own thread.
#[pyclass(frozen, name = "Worker")]
struct PyWorker {
    /// `None` only while being dropped.
    worker: Option<Worker>,
}

impl PyWorker {
    fn worker(&self) -> PyResult<&Worker> {
        self.worker.as_ref().ok_or_else(|| raise(&Failure::Closed))
    }
}

impl Drop for PyWorker {
    fn drop(&mut self) {
        let worker = self.worker.take();
        // its thread may be waiting for the lock to call back into Python
        Python::attach(|py| py.detach(move || drop(worker)));
    }
}

#[pymethods]
impl PyWorker {
    /// Connects and logs in, as the JSON of a `Login` says.
    #[staticmethod]
    fn login(py: Python<'_>, login: &str) -> PyResult<Self> {
        let login: Login = serde_json::from_str(login).map_err(|e| raise(&invalid(e)))?;
        let (done, joined) = channel();
        std::thread::spawn(move || {
            // if the wait was given up, the client is dropped here and leaves
            let _ = done.send(Worker::login(login));
        });
        match wait(py, joined)? {
            Ok(worker) => Ok(Self {
                worker: Some(worker),
            }),
            Err(failure) => Err(raise(&failure)),
        }
    }

    /// Does what the request says and waits for the answer. An interrupted
    /// wait gives the request up.
    fn request(&self, py: Python<'_>, request: &str) -> PyResult<(bool, String)> {
        let worker = self.worker()?;
        let request = match parse(request) {
            Ok(request) => request,
            Err(failure) => return Ok(pack(Err(failure))),
        };
        let (done, answer) = channel();
        let id = py.detach(|| {
            worker.request_with(request, move |answer| {
                let _ = done.send(answer);
            })
        });
        wait(py, answer).map(pack).inspect_err(|_| {
            py.detach(|| worker.request_with(Request::Cancel { id: Some(id) }, |_| {}));
        })
    }

    /// Asks without waiting; `answer(ok, json)` is called from the client's
    /// thread with what it comes to. Gives the id to cancel it by.
    fn send(&self, py: Python<'_>, request: &str, answer: Py<PyAny>) -> PyResult<u64> {
        let worker = self.worker()?;
        let request = parse(request).map_err(|f| raise(&f))?;
        Ok(py.detach(|| {
            worker.request_with(request, move |result| {
                let (ok, text) = pack(result);
                Python::attach(|py| {
                    if let Err(e) = answer.call1(py, (ok, text)) {
                        e.write_unraisable(py, None);
                    }
                });
            })
        }))
    }

    /// Asks without waiting; the answer comes among the events.
    fn start(&self, py: Python<'_>, request: &str) -> PyResult<u64> {
        let worker = self.worker()?;
        let request = parse(request).map_err(|f| raise(&f))?;
        Ok(py.detach(|| worker.start(request)))
    }

    /// `("event", json)`, `("timeout", None)` or `("ended", json or None)`,
    /// waiting up to `timeout` seconds, or for as long as it takes.
    #[pyo3(signature = (timeout=None))]
    fn next_event(
        &self,
        py: Python<'_>,
        timeout: Option<f64>,
    ) -> PyResult<(&'static str, Option<String>)> {
        let worker = self.worker()?;
        let end = match timeout {
            Some(seconds) => {
                let limit = Duration::try_from_secs_f64(seconds.max(0.0));
                Instant::now().checked_add(limit.map_err(|e| raise(&invalid(e)))?)
            }
            None => None,
        };
        loop {
            let left = end.map_or(SLICE, |end| {
                end.saturating_duration_since(Instant::now()).min(SLICE)
            });
            match py.detach(|| worker.next_event(left)) {
                Next::Event(event) => return Ok(("event", Some(event.to_string()))),
                Next::Ended(why) => return Ok(("ended", why.map(|why| why.to_string()))),
                Next::Timeout => py.check_signals()?,
            }
            if end.is_some_and(|end| Instant::now() >= end) {
                return Ok(("timeout", None));
            }
        }
    }

    /// Sets what is called, from the client's thread, when there is an event
    /// to read after there was none.
    #[pyo3(signature = (notify=None))]
    fn set_notify(&self, py: Python<'_>, notify: Option<Py<PyAny>>) -> PyResult<()> {
        let worker = self.worker()?;
        let notify = notify.map(|notify| -> ferris_luanti_bindings::Notify {
            Box::new(move || {
                Python::attach(|py| {
                    if let Err(e) = notify.call0(py) {
                        e.write_unraisable(py, None);
                    }
                });
            })
        });
        py.detach(|| worker.set_notify(notify));
        Ok(())
    }

    /// Leaves out events of these kinds.
    fn ignore_events(&self, kinds: Vec<String>) -> PyResult<()> {
        self.worker()?.ignore_events(kinds);
        Ok(())
    }

    /// How many events were dropped because too many were waiting.
    fn dropped_events(&self) -> PyResult<u64> {
        Ok(self.worker()?.dropped_events())
    }

    /// Whether the connection has ended.
    fn closed(&self) -> PyResult<bool> {
        Ok(self.worker()?.closed())
    }

    /// Leaves the server, and says how many chat messages and commands were
    /// never sent. Does nothing, and says 0, if it already has.
    fn close(&self, py: Python<'_>) -> PyResult<u64> {
        let worker = self.worker()?;
        match py.detach(|| worker.request(Request::Disconnect)) {
            Ok(left) => Ok(left["unsent_chat"].as_u64().unwrap_or_default()),
            Err(Failure::Closed) => Ok(0),
            Err(failure) => Err(raise(&failure)),
        }
    }
}

/// Checks that a request can be read, without a client to ask.
#[pyfunction]
fn check(request: &str) -> PyResult<()> {
    parse(request).map(drop).map_err(|f| raise(&f))
}

/// The native part of `ferris_luanti`.
#[pymodule]
fn _native(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add("__version__", env!("CARGO_PKG_VERSION"))?;
    module.add("NativeError", module.py().get_type::<NativeError>())?;
    module.add_class::<PyWorker>()?;
    module.add_function(wrap_pyfunction!(check, module)?)
}
