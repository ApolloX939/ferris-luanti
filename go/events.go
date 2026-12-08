package ferrisluanti

import (
	"context"
	"encoding/json"
	"fmt"
	"iter"
)

// Event is something that happened.
type Event struct {
	// Kind is its name, such as "Chat".
	Kind string
	// Data is what it carries, as JSON; nil for an event that is only a name.
	Data json.RawMessage
}

// NextEvent waits for the next thing that happens.
//
// After the last event the error is [ErrClosed]: exactly that for an ordinary
// end, and wrapping why if the connection was lost.
//
// Events not read wait, up to 100,000 of them; beyond that the oldest are
// dropped and counted ([Client.DroppedEvents]).
func (c *Client) NextEvent(ctx context.Context) (Event, error) {
	if err := ctx.Err(); err != nil {
		return Event{}, err
	}
	select {
	case raw, more := <-c.helper.events:
		if !more {
			if c.isClosed() {
				return Event{}, ErrClosed
			}
			return Event{}, c.helper.why
		}
		c.helper.took()
		return parseEvent(raw)
	case <-ctx.Done():
		return Event{}, ctx.Err()
	}
}

// parseEvent reads "Ready", or {"Chat": {...}}.
func parseEvent(raw json.RawMessage) (Event, error) {
	var name string
	if json.Unmarshal(raw, &name) == nil {
		return Event{Kind: name}, nil
	}
	var named map[string]json.RawMessage
	if err := json.Unmarshal(raw, &named); err != nil || len(named) != 1 {
		return Event{}, fmt.Errorf("ferrisluanti: not an event: %s", raw)
	}
	var event Event
	for kind, data := range named {
		event = Event{Kind: kind, Data: data}
	}
	return event, nil
}

// Events gives events as they happen, for a range loop. The loop ends at an
// ordinary end of the connection; a lost one, or ctx being done, is the last
// thing it gives, as an error.
func (c *Client) Events(ctx context.Context) iter.Seq2[Event, error] {
	return func(yield func(Event, error) bool) {
		for {
			event, err := c.NextEvent(ctx)
			if err == ErrClosed {
				return
			}
			if !yield(event, err) || err != nil {
				return
			}
		}
	}
}

// IgnoreEvents leaves out events of these kinds, such as "ObjectMoved", those
// still waiting in the helper included. It replaces what was ignored before.
func (c *Client) IgnoreEvents(ctx context.Context, kinds ...string) error {
	if c.isClosed() {
		return ErrClosed
	}
	if kinds == nil {
		kinds = []string{}
	}
	_, err := c.helper.ask(ctx, func(id uint64) any {
		return map[string]any{"ignore_events": map[string]any{"id": id, "kinds": kinds}}
	})
	return err
}

// DroppedEvents says how many events were dropped because too many were
// waiting.
func (c *Client) DroppedEvents(ctx context.Context) (uint64, error) {
	if c.isClosed() {
		return 0, ErrClosed
	}
	answer, err := c.helper.ask(ctx, func(id uint64) any {
		return map[string]any{"dropped_events": map[string]any{"id": id}}
	})
	if err != nil {
		return 0, err
	}
	var dropped uint64
	err = json.Unmarshal(answer, &dropped)
	return dropped, err
}
