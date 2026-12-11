//! Letting viewers watch the client (`ferris_luanti::viewer`).

use ferris_luanti::Client;
use ferris_luanti::session::AuthProvider;
use ferris_luanti::viewer::{Options, Viewers};
use serde::Serialize;

use crate::Failure;
use crate::worker::{Answer, json};

/// The answer to `AcceptViewers`.
#[derive(Serialize)]
struct Accepting<'a> {
    address: String,
    token: &'a str,
}

/// Starts accepting viewers, in place of any accepted before.
pub(crate) fn accept<A: AuthProvider + 'static>(
    viewers: &mut Option<Viewers>,
    client: &mut Client<A>,
    address: Option<String>,
    token: Option<String>,
) -> Answer {
    let mut options = Options::default();
    if let Some(address) = address {
        options.address = address
            .parse()
            .map_err(|e| Failure::Invalid(format!("{address}: {e}")))?;
    }
    options.token = token;
    // first, so that the port the old ones had is free
    *viewers = None;
    let listening = Viewers::listen(options)
        .map_err(|e| Failure::Invalid(format!("cannot accept viewers: {e}")))?;
    listening.watch(client);
    let answer = json(&Accepting {
        address: listening.address().to_string(),
        token: listening.token(),
    });
    *viewers = Some(listening);
    answer
}

#[cfg(test)]
mod tests {
    use ferris_luanti::viewer::link::{Control, Status, ToViewer};
    use ferris_luanti::viewer::{Incoming, connect};
    use serde_json::{Value, json};

    use crate::testing::Fake;
    use crate::worker::tests::{ask, joined};

    fn linked(answer: &Value) -> Incoming {
        let text = |key: &str| answer[key].as_str().unwrap();
        connect(text("address"), text("token")).unwrap()
    }

    /// Reads frames until one fits.
    fn until(viewer: &mut Incoming, fits: impl Fn(&ToViewer) -> bool) {
        while !fits(&viewer.next_frame().unwrap()) {}
    }

    #[test]
    fn viewers_are_accepted_and_told_what_the_bot_is_doing() {
        let server = Fake::start();
        let worker = joined(&server);
        // said before anyone can watch, it is no error
        let doing = |text: &str| ask(&worker, json!({"Activity": {"text": text}}));
        assert_eq!(doing("early").unwrap(), Value::Null);
        let allow = |allowed: bool| ask(&worker, json!({"AllowControl": {"allowed": allowed}}));
        assert_eq!(allow(true).unwrap(), Value::Null);

        let answer = ask(&worker, json!({"AcceptViewers": {}})).unwrap();
        let address = answer["address"].as_str().unwrap();
        assert!(address.starts_with("127.0.0.1:"), "{address}");
        let mut viewer = linked(&answer);
        until(&mut viewer, |frame| {
            *frame == ToViewer::Status(Status::Playing)
        });
        until(&mut viewer, |frame| {
            matches!(frame, ToViewer::Welcome { player_name, server, .. }
                    if player_name == "alice"
                        && server.as_ref().is_some_and(|at| at.starts_with("127.0.0.1:")))
        });
        doing("mining").unwrap();
        until(&mut viewer, |frame| {
            *frame == ToViewer::Activity("mining".into())
        });
        // allowed before there were viewers does not count for these
        allow(true).unwrap();
        until(&mut viewer, |frame| {
            *frame == ToViewer::Control(Control::Free)
        });
        allow(false).unwrap();
        until(&mut viewer, |frame| {
            *frame == ToViewer::Control(Control::Off)
        });

        // accepting again closes those there were
        let again = ask(&worker, json!({"AcceptViewers": {"token": "mine"}})).unwrap();
        assert_eq!(again["token"], "mine");
        while viewer.next_frame().is_ok() {}
        let mut viewer = linked(&again);
        until(&mut viewer, |frame| {
            matches!(frame, ToViewer::Welcome { .. })
        });

        let bad = ask(&worker, json!({"AcceptViewers": {"address": "nowhere"}}));
        let bad = bad.unwrap_err().to_string();
        assert!(bad.contains("nowhere"), "{bad}");
    }
}
