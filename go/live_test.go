package ferrisluanti

// Against the real helper and a real server. Both are named by environment
// variables, and without them these are skipped:
//
//	FERRIS_LUANTI_HELPER       the built ferris-luanti-ipc program
//	FERRIS_LUANTI_TEST_SERVER  a throwaway server from docker/luanti-test,
//	                           such as 127.0.0.1:30010

import (
	"context"
	"errors"
	"fmt"
	"net"
	"os"
	"strings"
	"testing"
	"time"
)

func realOptions(t *testing.T, server string) Options {
	helper := os.Getenv("FERRIS_LUANTI_HELPER")
	if helper == "" {
		t.Skip("FERRIS_LUANTI_HELPER is not set")
	}
	return Options{
		Helper: helper,
		Server: server,
		// a name of its own, so that each run registers anew
		Name:     fmt.Sprintf("go%d", time.Now().UnixNano()%100_000_000),
		Password: "golang",
	}
}

func TestALoginThatNobodyAnswersCanBeGivenUp(t *testing.T) {
	silent, err := net.ListenPacket("udp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	defer silent.Close()
	options := realOptions(t, silent.LocalAddr().String())
	ctx, cancel := context.WithTimeout(t.Context(), time.Second)
	defer cancel()
	start := time.Now()
	if _, err := Login(ctx, options); !errors.Is(err, context.DeadlineExceeded) {
		t.Errorf("%v", err)
	}
	if took := time.Since(start); took > 10*time.Second {
		t.Errorf("it took %v", took)
	}
}

func TestABotOnARealServer(t *testing.T) {
	server := os.Getenv("FERRIS_LUANTI_TEST_SERVER")
	if server == "" {
		t.Skip("FERRIS_LUANTI_TEST_SERVER is not set")
	}
	ctx, cancel := context.WithTimeout(t.Context(), time.Minute)
	defer cancel()
	options := realOptions(t, server)
	client, err := Login(ctx, options)
	if err != nil {
		t.Fatal(err)
	}
	defer client.Close()

	state, err := client.Request(ctx, "State")
	if err != nil || string(state) != `"Ready"` {
		t.Fatalf("%s, %v", state, err)
	}
	_, err = client.Request(ctx, map[string]any{"SendChat": map[string]any{"text": "hello from Go"}})
	if err != nil {
		t.Fatal(err)
	}
	commands, err := client.Request(ctx, map[string]any{"ListCommands": map[string]any{}})
	if err != nil || !strings.Contains(string(commands), "help") {
		t.Errorf("%s, %v", commands, err)
	}
	for event, err := range client.Events(ctx) {
		if err != nil {
			t.Fatal(err)
		}
		if _, ok := event.(Chat); ok {
			break
		}
	}

	unsent, err := client.Close()
	if err != nil || unsent != 0 {
		t.Errorf("%d, %v", unsent, err)
	}
	var denied *DeniedError
	options.Password = "wrong"
	if _, err := Login(ctx, options); !errors.As(err, &denied) {
		t.Errorf("%v", err)
	}
}
