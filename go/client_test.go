package ferrisluanti

import (
	"context"
	"encoding/json"
	"errors"
	"os"
	"strings"
	"testing"
	"time"
)

func testContext(t *testing.T) context.Context {
	ctx, cancel := context.WithTimeout(t.Context(), 10*time.Second)
	t.Cleanup(cancel)
	return ctx
}

// options for a made-up helper in the given mode.
func options(t *testing.T, mode string) Options {
	t.Setenv(fakeHelper, mode)
	return Options{Helper: os.Args[0], Server: "host:30000", Name: "bot", Password: "secret"}
}

func login(t *testing.T) *Client {
	t.Helper()
	client, err := Login(testContext(t), options(t, "plain"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { client.Close() })
	return client
}

func TestLoginSaysWhereAndWho(t *testing.T) {
	client := login(t)
	said, err := client.Request(testContext(t), "State")
	if err != nil {
		t.Fatal(err)
	}
	want := `{"server":"host:30000","password":"secret","config":{"player_name":"bot"}}`
	if string(said) != want {
		t.Errorf("the login was %s", said)
	}
}

func TestARequestIsSentAsItsJSON(t *testing.T) {
	client := login(t)
	request := map[string]any{"SendChat": map[string]any{"text": "hi"}}
	answer, err := client.Request(testContext(t), request)
	if err != nil || string(answer) != `{"SendChat":{"text":"hi"}}` {
		t.Errorf("%s, %v", answer, err)
	}
}

func TestAFailureCanBeToldApart(t *testing.T) {
	client := login(t)
	_, err := client.Request(testContext(t), "Respawn")
	if !errors.Is(err, ErrCanceled) || errors.Is(err, ErrClosed) {
		t.Errorf("%v", err)
	}
	var failure *Error
	if !errors.As(err, &failure) || failure.Message != "no, because" {
		t.Errorf("%#v", err)
	}
}

func TestARefusedLoginSaysWhy(t *testing.T) {
	_, err := Login(testContext(t), options(t, "refusing"))
	var denied *DeniedError
	if !errors.As(err, &denied) || denied.Reason != "WrongPassword" {
		t.Errorf("%#v", err)
	}
}

func TestAHelperOfAnotherProtocolIsRefused(t *testing.T) {
	_, err := Login(testContext(t), options(t, "newer"))
	if err == nil || !strings.Contains(err.Error(), "9.0.0") {
		t.Errorf("%v", err)
	}
}

func TestAMissingHelperSaysWhereToGetOne(t *testing.T) {
	o := options(t, "plain")
	o.Helper = ""
	t.Setenv("PATH", t.TempDir())
	_, err := Login(testContext(t), o)
	if err == nil || !strings.Contains(err.Error(), "releases") {
		t.Errorf("%v", err)
	}
}

func TestCloseSaysWhatWasNeverSent(t *testing.T) {
	client := login(t)
	unsent, err := client.Close()
	if err != nil || unsent != 3 {
		t.Errorf("%d, %v", unsent, err)
	}
	// and again does nothing
	unsent, err = client.Close()
	if err != nil || unsent != 0 {
		t.Errorf("%d, %v", unsent, err)
	}
	_, err = client.Request(testContext(t), "State")
	if !errors.Is(err, ErrClosed) {
		t.Errorf("%v", err)
	}
}

func TestAHelperThatDiesFailsWhatWaits(t *testing.T) {
	client := login(t)
	_, err := client.Request(testContext(t), "Players")
	if !errors.Is(err, ErrClosed) {
		t.Errorf("%v", err)
	}
	_, err = client.Request(testContext(t), json.RawMessage(`"State"`))
	if !errors.Is(err, ErrClosed) {
		t.Errorf("%v", err)
	}
}
