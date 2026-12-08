//! Everything a program meets in the public API can be named through the
//! facade. Most of this is checked by compiling.

use ferris_luanti::prelude::*;
use ferris_luanti::transport::connection::{CloseReason, ConnError, Connection, Incoming};
use ferris_luanti::transport::split::SplitError;

#[test]
fn what_errors_and_methods_carry_can_be_named() {
    // `ClientError::ClosedDuringJoin` says why
    let closed = ClientError::ClosedDuringJoin(CloseReason::Remote);
    assert!(matches!(
        closed,
        ClientError::ClosedDuringJoin(CloseReason::Remote)
    ));
    // `TransportError` carries the connection's own errors
    let _: fn(ConnError) -> ferris_luanti::net::TransportError = Into::into;
    let _: fn(SplitError) -> ConnError = Into::into;
    // `UdpTransport::connection` and `UdpTransport::next` give these
    let _: fn(&ferris_luanti::net::UdpTransport) -> &Connection =
        ferris_luanti::net::UdpTransport::connection;
    let _: Option<Incoming> = None;
}
