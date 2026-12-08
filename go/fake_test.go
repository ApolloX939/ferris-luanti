package ferrisluanti

// A made-up helper: the test binary, run again with fakeHelper set.

import (
	"bufio"
	"encoding/json"
	"fmt"
	"os"
	"testing"
)

const fakeHelper = "FERRIS_LUANTI_FAKE_HELPER"

func TestMain(m *testing.M) {
	if mode := os.Getenv(fakeHelper); mode != "" {
		fake(mode)
		return
	}
	os.Exit(m.Run())
}

type message struct {
	Login *struct {
		ID    uint64          `json:"id"`
		Login json.RawMessage `json:"login"`
	} `json:"login"`
	Request *struct {
		ID      uint64          `json:"id"`
		Request json.RawMessage `json:"request"`
	} `json:"request"`
	Cancel *struct {
		ID uint64 `json:"id"`
	} `json:"cancel"`
	Events *struct {
		Count int `json:"count"`
	} `json:"events"`
	IgnoreEvents *struct {
		ID    uint64   `json:"id"`
		Kinds []string `json:"kinds"`
	} `json:"ignore_events"`
	DroppedEvents *struct {
		ID uint64 `json:"id"`
	} `json:"dropped_events"`
}

// howMany events the helper has in modes "events" and "lost".
const howMany = 200

func say(format string, args ...any) {
	fmt.Printf(format+"\n", args...)
}

func ok(id uint64, value string) {
	say(`{"answer":{"id":%d,"ok":%s}}`, id, value)
}

func refuse(id uint64, detail string) {
	say(`{"answer":{"id":%d,"error":{"message":"no, because","error":%s}}}`, id, detail)
}

// fake answers requests by what they are: "Respawn" is refused as canceled,
// "State" gets back what the login said, "Players" ends the program without an
// answer, "ListCommands" waits to be canceled, "Status" says how many were, and
// Disconnect says three messages were never sent.
func fake(mode string) {
	if mode == "newer" {
		say(`{"hello":{"version":"9.0.0","protocol":2}}`)
	} else {
		say(`{"hello":{"version":"0.1.0","protocol":1}}`)
	}
	var login json.RawMessage
	var waiting, canceled, sent int
	var ignored []string
	lines := bufio.NewScanner(os.Stdin)
	for lines.Scan() {
		var m message
		if err := json.Unmarshal(lines.Bytes(), &m); err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(2)
		}
		switch {
		case m.Cancel != nil:
			if int(m.Cancel.ID) == waiting {
				canceled++
				refuse(m.Cancel.ID, `"Canceled"`)
			}
		case m.Events != nil && (mode == "events" || mode == "lost"):
			for range m.Events.Count {
				if sent == howMany {
					break
				}
				sent++
				say(`{"event":{"Chat":{"kind":"Raw","sender":"","message":"hi","timestamp":%d}}}`, sent)
				if sent == howMany {
					if mode == "lost" {
						say(`{"ended":{"message":"timed out","error":{"Client":"Timeout"}}}`)
					} else {
						say(`{"ended":null}`)
					}
				}
			}
		case m.Events != nil:
			// a bare name, and then nothing more
			if sent == 0 {
				sent++
				say(`{"event":"Ready"}`)
			}
		case m.IgnoreEvents != nil:
			ignored = m.IgnoreEvents.Kinds
			ok(m.IgnoreEvents.ID, "null")
		case m.DroppedEvents != nil:
			ok(m.DroppedEvents.ID, fmt.Sprint(len(ignored)))
		case m.Login != nil:
			login = m.Login.Login
			if mode == "refusing" {
				refuse(m.Login.ID, `{"Client":{"Denied":{"reason":"WrongPassword","custom_reason":""}}}`)
			} else {
				ok(m.Login.ID, "null")
			}
		case m.Request != nil:
			switch id := m.Request.ID; string(m.Request.Request) {
			case `"State"`:
				ok(id, string(login))
			case `"Respawn"`:
				refuse(id, `"Canceled"`)
			case `"Players"`:
				os.Exit(3)
			case `{"ListCommands":{}}`:
				waiting = int(id)
			case `"Status"`:
				ok(id, fmt.Sprint(canceled))
			case `"Disconnect"`:
				ok(id, `{"unsent_chat":3}`)
			default:
				ok(id, string(m.Request.Request))
			}
		}
	}
	if err := lines.Err(); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(2)
	}
}
