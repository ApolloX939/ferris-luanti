package ferrisluanti

import (
	"context"
	"errors"
	"testing"
	"time"
)

func loginAs(t *testing.T, mode string) *Client {
	t.Helper()
	client, err := Login(testContext(t), options(t, mode))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { client.Close() })
	return client
}

func TestEveryEventArrivesInOrder(t *testing.T) {
	client := loginAs(t, "events")
	var got []string
	for event, err := range client.Events(testContext(t)) {
		if err != nil {
			t.Fatal(err)
		}
		if event.Kind != "Chat" {
			t.Fatalf("%q", event.Kind)
		}
		got = append(got, string(event.Data))
	}
	// far more than are asked for at once
	if len(got) != howMany || got[0] != `{"number":1}` || got[howMany-1] != `{"number":200}` {
		t.Errorf("%d: %v", len(got), got)
	}
	_, err := client.NextEvent(testContext(t))
	if !errors.Is(err, ErrClosed) {
		t.Errorf("%v", err)
	}
}

func TestALostConnectionSaysWhy(t *testing.T) {
	client := loginAs(t, "lost")
	var last error
	count := 0
	for _, err := range client.Events(testContext(t)) {
		if err != nil {
			last = err
		} else {
			count++
		}
	}
	var failure *Error
	if count != howMany || !errors.Is(last, ErrClosed) ||
		!errors.As(last, &failure) || failure.Message != "timed out" {
		t.Errorf("%d, %v", count, last)
	}
}

func TestAnEventWithNothingToSayHasNoData(t *testing.T) {
	client := login(t)
	event, err := client.NextEvent(testContext(t))
	if err != nil || event.Kind != "Ready" || event.Data != nil {
		t.Errorf("%#v, %v", event, err)
	}
	ctx, cancel := context.WithTimeout(t.Context(), 50*time.Millisecond)
	defer cancel()
	if _, err := client.NextEvent(ctx); !errors.Is(err, context.DeadlineExceeded) {
		t.Errorf("%v", err)
	}
}

func TestGivingUpARequestCancelsIt(t *testing.T) {
	client := login(t)
	ctx, cancel := context.WithTimeout(t.Context(), 50*time.Millisecond)
	defer cancel()
	_, err := client.Request(ctx, map[string]any{"ListCommands": map[string]any{}})
	if !errors.Is(err, context.DeadlineExceeded) {
		t.Fatalf("%v", err)
	}
	canceled, err := client.Request(testContext(t), "Status")
	if err != nil || string(canceled) != "1" {
		t.Errorf("%s, %v", canceled, err)
	}
}

func TestEventsCanBeIgnoredAndTheDroppedOnesCounted(t *testing.T) {
	client := login(t)
	if err := client.IgnoreEvents(testContext(t), "ObjectMoved", "TimeOfDay"); err != nil {
		t.Fatal(err)
	}
	dropped, err := client.DroppedEvents(testContext(t))
	if err != nil || dropped != 2 {
		t.Errorf("%d, %v", dropped, err)
	}
}
