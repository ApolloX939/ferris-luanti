//! The `storage` feature brings long-term memory through the facade.
#![cfg(feature = "storage")]
// a test program: failing is how it reports
#![allow(clippy::unwrap_used)]

use ferris_luanti::storage::memory::{Memory, StorageError};

#[tokio::test]
async fn long_term_memory_is_reached_through_the_facade() {
    let opened = Memory::open("nowhere:", "server").await;
    assert!(matches!(opened, Err(StorageError::UnknownUrl)));
}
