//! One client on standard input and output; see the library for the messages.

use std::io::stdin;

use ferris_luanti_bindings::Worker;

fn main() {
    ferris_luanti_ipc::serve(stdin().lock(), std::io::stdout(), Worker::login);
}
