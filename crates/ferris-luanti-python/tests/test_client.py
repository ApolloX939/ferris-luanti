"""What needs no server: errors, events and the client's own thread."""

import _thread
import socket
import threading
import time

import pytest

import ferris_luanti
from ferris_luanti import _native

def login(server="127.0.0.1:9", **settings):
    return ferris_luanti.Client.login(server, "bot", "secret", **settings)


@pytest.fixture
def silent():
    """The address of a server that never answers."""
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as listening:
        listening.bind(("127.0.0.1", 0))
        yield "127.0.0.1:%d" % listening.getsockname()[1]


def test_a_request_is_checked_by_the_rust_side():
    _native.check('"State"')
    _native.check('{"SendChat": {"text": "hi"}}')
    with pytest.raises(_native.NativeError, match="Nope"):
        _native.check('"Nope"')


def test_a_misspelled_setting_is_refused():
    with pytest.raises(ferris_luanti.Error, match="veiw_range") as raised:
        login(veiw_range=2)
    assert "Invalid" in raised.value.error


def test_a_database_that_cannot_be_opened_says_so():
    with pytest.raises(ferris_luanti.Error) as raised:
        login(memory={"url": "nonsense:x", "name": "n"})
    assert "Storage" in raised.value.error


def test_a_server_that_does_not_answer_ends_the_login(silent):
    with pytest.raises(ferris_luanti.Error):
        login(silent, join_timeout=0.5)


def test_waiting_to_join_can_be_interrupted(silent):
    threading.Timer(0.5, _thread.interrupt_main).start()
    started = time.monotonic()
    with pytest.raises(KeyboardInterrupt):
        login(silent, join_timeout=20)
    assert time.monotonic() - started < 10


def test_errors_are_told_apart():
    def kind(error):
        return type(ferris_luanti.Error.from_failure({"message": "m", "error": error}))

    assert kind("Canceled") is ferris_luanti.Canceled
    assert kind("Closed") is ferris_luanti.Closed
    denied = {"Client": {"Denied": {"reason": "WrongPassword", "custom_reason": ""}}}
    assert kind(denied) is ferris_luanti.Denied
    assert kind({"Client": "NoAnswer"}) is ferris_luanti.Error
    assert issubclass(ferris_luanti.Denied, ferris_luanti.Error)


def test_an_event_has_a_kind_and_its_details():
    ready = ferris_luanti.Event.from_json("Ready")
    assert (ready.kind, ready.fields) == ("Ready", {})
    chat = ferris_luanti.Event.from_json({"Chat": {"sender": "", "message": "<a> hi"}})
    assert chat.kind == "Chat"
    assert chat.message == chat["message"] == "<a> hi"
    assert chat.get("missing") is None
    with pytest.raises(AttributeError, match="Chat"):
        chat.missing
    # a detail that is not a set of named ones is `value`
    other = ferris_luanti.Event.from_json({"Message": [1, 2]})
    assert other.value == [1, 2]


class FakeWorker:
    """Stands in for the native one: remembers what was asked."""

    def __init__(self, events=(), answers=()):
        self.asked = []
        self.events = list(events)
        self.answers = list(answers)
        self.closed_by_us = False

    def request(self, request):
        self.asked.append(request)
        return self.answers.pop(0) if self.answers else (True, "null")

    def start(self, request):
        self.asked.append(request)
        return 7

    def next_event(self, timeout):
        return self.events.pop(0) if self.events else ("ended", None)

    def close(self):
        self.closed_by_us = True
        return 2


def test_a_request_goes_through_and_its_answer_comes_back():
    worker = FakeWorker(answers=[(True, '["a"]'), (False, '{"message": "no", "error": "Closed"}')])
    bot = ferris_luanti.Client(worker)
    assert bot.request("Players") == ["a"]
    assert worker.asked == ['"Players"']
    with pytest.raises(ferris_luanti.Closed, match="no"):
        bot.request("Players")
    assert bot.start({"SendChat": {"text": "hi"}}) == 7


def test_events_are_read_until_the_end():
    worker = FakeWorker(events=[("event", '"Ready"'), ("timeout", None), ("ended", None)])
    with ferris_luanti.Client(worker) as bot:
        seen = [event and event.kind for event in bot.events(timeout=0.1)]
    assert seen == ["Ready", None]
    assert worker.closed_by_us


def test_a_connection_that_failed_raises_when_the_events_end():
    why = '{"message": "lost", "error": {"Client": "NoAnswer"}}'
    bot = ferris_luanti.Client(FakeWorker(events=[("ended", why)]))
    with pytest.raises(ferris_luanti.Error, match="lost"):
        list(bot.events())


def test_closing_says_how_much_chat_was_never_sent():
    assert ferris_luanti.Client(FakeWorker()).close() == 2
