package ferrisluanti

import (
	"context"
	"encoding/json"
	"fmt"
	"iter"
)

// Event is something that happened. A type switch tells which:
//
//	switch e := event.(type) {
//	case ferrisluanti.Chat:
//		fmt.Println(e.Message)
//	case ferrisluanti.Died:
//		bot.Respawn(ctx)
//	}
type Event interface {
	// Kind is the event's name, such as "Chat".
	Kind() string
}

// ChatKind is what sort of chat message it is.
type ChatKind string

// The sorts. Ordinary chat is Raw, with "<name> text" as the message.
const (
	ChatRaw      ChatKind = "Raw"
	ChatNormal   ChatKind = "Normal"
	ChatAnnounce ChatKind = "Announce"
	ChatSystem   ChatKind = "System"
)

// ReconnectCause is why the client is reconnecting.
type ReconnectCause string

// MediaSource is where a media file came from.
type MediaSource string

// Authenticated says the login succeeded.
type Authenticated struct {
	MapSeed         uint64  `json:"map_seed"`
	SendInterval    float32 `json:"send_interval"`
	SudoAuthMethods uint32  `json:"sudo_auth_methods"`
}

// Denied says the server refused the player; the connection is over.
type Denied struct {
	Reason       DenyReason `json:"reason"`
	CustomReason string     `json:"custom_reason"`
	Reconnect    bool       `json:"reconnect"`
}

// Reconnecting says the connection ended and the client will try again.
type Reconnecting struct {
	Cause    ReconnectCause `json:"cause"`
	Attempt  uint32         `json:"attempt"`
	Attempts uint32         `json:"attempts"`
	Delay    Seconds        `json:"delay"`
}

// ItemDefinitions says the server's items arrived.
type ItemDefinitions struct {
	Count int `json:"count"`
}

// NodeDefinitions says the server's nodes arrived.
type NodeDefinitions struct {
	Count int `json:"count"`
}

// MediaAnnounced says what media files the server has.
type MediaAnnounced struct {
	Count         int    `json:"count"`
	Wanted        int    `json:"wanted"`
	RemoteServers string `json:"remote_servers"`
}

// MediaReceived says a media file is there.
type MediaReceived struct {
	Name string   `json:"name"`
	SHA1 [20]byte `json:"sha1"`
	Size int      `json:"size"`
	// Data is the contents, if the settings ask for them.
	Data   Bytes       `json:"data"`
	Source MediaSource `json:"source"`
}

// MediaRejected says a media file did not match what was announced.
type MediaRejected struct {
	Name string `json:"name"`
}

// Ready says the join is complete.
type Ready struct{}

// BlockReceived says a map block arrived.
type BlockReceived struct {
	Pos Pos `json:"pos"`
}

// NodeChanged says a node changed.
type NodeChanged struct {
	Pos  Pos  `json:"pos"`
	Node Node `json:"node"`
}

// DigFinishSent says a dig has taken its time; the node changing is the
// server's answer.
type DigFinishSent struct {
	Pos Pos `json:"pos"`
}

// ObjectAdded says an object came into range.
type ObjectAdded struct {
	ID uint16 `json:"id"`
}

// ObjectRemoved says an object left.
type ObjectRemoved struct {
	ID uint16 `json:"id"`
}

// ObjectMoved says an object moved.
type ObjectMoved struct {
	ID uint16 `json:"id"`
}

// ObjectChanged says something else about an object changed.
type ObjectChanged struct {
	ID uint16 `json:"id"`
}

// PlayerListChanged says a player joined or left.
type PlayerListChanged struct{}

// ShowFormspec says the server shows a form, or, with an empty Formspec,
// closes it.
type ShowFormspec struct {
	Formname string `json:"formname"`
	Formspec string `json:"formspec"`
}

// Died says the player is dead.
type Died struct{}

// InventoryFormspecChanged says the inventory screen has a new form.
type InventoryFormspecChanged struct{}

// NodeMetadataChanged says what a node carries changed.
type NodeMetadataChanged struct {
	Pos Pos `json:"pos"`
}

// BlocksForgotten says map blocks were dropped. Positions names them; Blocks
// has their contents instead if the login asked for that.
type BlocksForgotten struct {
	Positions []Pos                 `json:"positions,omitzero"`
	Blocks    []Pair[Pos, MapBlock] `json:"blocks,omitzero"`
}

// Moved says the server moved the player.
type Moved struct {
	Position Vec3    `json:"position"`
	Pitch    float32 `json:"pitch"`
	Yaw      float32 `json:"yaw"`
}

// InventoryChanged says the player's inventory arrived.
type InventoryChanged struct {
	SkipWieldAnim bool `json:"skip_wield_anim"`
}

// HotbarSizeChanged says how many slots the hotbar has.
type HotbarSizeChanged struct {
	Slots uint8 `json:"slots"`
}

// DetachedInventoryChanged says a detached inventory was sent or removed.
type DetachedInventoryChanged struct {
	Name string `json:"name"`
}

// HealthChanged says the player's health.
type HealthChanged struct {
	HP           uint16 `json:"hp"`
	DamageEffect bool   `json:"damage_effect"`
}

// BreathChanged says the player's breath.
type BreathChanged struct {
	Breath uint16 `json:"breath"`
}

// PrivilegesChanged says the player's privileges arrived.
type PrivilegesChanged struct{}

// Chat is a line of chat, or part of a command's answer.
type Chat struct {
	// Type is what sort of message it is.
	Type      ChatKind `json:"kind"`
	Sender    string   `json:"sender"`
	Message   string   `json:"message"`
	Timestamp uint64   `json:"timestamp"`
}

// Message is a message of the protocol that the library does not handle, as
// JSON.
type Message struct {
	Raw json.RawMessage
}

// UnknownEvent is an event this version of the package has no type for.
type UnknownEvent struct {
	Name string
	Data json.RawMessage
}

// Kind gives the name of a Message.
func (Message) Kind() string { return "Message" }

// Kind gives the name the helper used.
func (e UnknownEvent) Kind() string { return e.Name }

// Kind gives "Authenticated".
func (Authenticated) Kind() string { return "Authenticated" }

// Kind gives "Denied".
func (Denied) Kind() string { return "Denied" }

// Kind gives "Reconnecting".
func (Reconnecting) Kind() string { return "Reconnecting" }

// Kind gives "ItemDefinitions".
func (ItemDefinitions) Kind() string { return "ItemDefinitions" }

// Kind gives "NodeDefinitions".
func (NodeDefinitions) Kind() string { return "NodeDefinitions" }

// Kind gives "MediaAnnounced".
func (MediaAnnounced) Kind() string { return "MediaAnnounced" }

// Kind gives "MediaReceived".
func (MediaReceived) Kind() string { return "MediaReceived" }

// Kind gives "MediaRejected".
func (MediaRejected) Kind() string { return "MediaRejected" }

// Kind gives "Ready".
func (Ready) Kind() string { return "Ready" }

// Kind gives "BlockReceived".
func (BlockReceived) Kind() string { return "BlockReceived" }

// Kind gives "NodeChanged".
func (NodeChanged) Kind() string { return "NodeChanged" }

// Kind gives "DigFinishSent".
func (DigFinishSent) Kind() string { return "DigFinishSent" }

// Kind gives "ObjectAdded".
func (ObjectAdded) Kind() string { return "ObjectAdded" }

// Kind gives "ObjectRemoved".
func (ObjectRemoved) Kind() string { return "ObjectRemoved" }

// Kind gives "ObjectMoved".
func (ObjectMoved) Kind() string { return "ObjectMoved" }

// Kind gives "ObjectChanged".
func (ObjectChanged) Kind() string { return "ObjectChanged" }

// Kind gives "PlayerListChanged".
func (PlayerListChanged) Kind() string { return "PlayerListChanged" }

// Kind gives "ShowFormspec".
func (ShowFormspec) Kind() string { return "ShowFormspec" }

// Kind gives "Died".
func (Died) Kind() string { return "Died" }

// Kind gives "InventoryFormspecChanged".
func (InventoryFormspecChanged) Kind() string { return "InventoryFormspecChanged" }

// Kind gives "NodeMetadataChanged".
func (NodeMetadataChanged) Kind() string { return "NodeMetadataChanged" }

// Kind gives "BlocksForgotten".
func (BlocksForgotten) Kind() string { return "BlocksForgotten" }

// Kind gives "Moved".
func (Moved) Kind() string { return "Moved" }

// Kind gives "InventoryChanged".
func (InventoryChanged) Kind() string { return "InventoryChanged" }

// Kind gives "HotbarSizeChanged".
func (HotbarSizeChanged) Kind() string { return "HotbarSizeChanged" }

// Kind gives "DetachedInventoryChanged".
func (DetachedInventoryChanged) Kind() string { return "DetachedInventoryChanged" }

// Kind gives "HealthChanged".
func (HealthChanged) Kind() string { return "HealthChanged" }

// Kind gives "BreathChanged".
func (BreathChanged) Kind() string { return "BreathChanged" }

// Kind gives "PrivilegesChanged".
func (PrivilegesChanged) Kind() string { return "PrivilegesChanged" }

// Kind gives "Chat".
func (Chat) Kind() string { return "Chat" }

func readEvent[E Event](data json.RawMessage) (Event, error) {
	var event E
	if data == nil {
		return event, nil
	}
	err := json.Unmarshal(data, &event)
	return event, err
}

var readers = map[string]func(json.RawMessage) (Event, error){
	"Authenticated":            readEvent[Authenticated],
	"Denied":                   readEvent[Denied],
	"Reconnecting":             readEvent[Reconnecting],
	"ItemDefinitions":          readEvent[ItemDefinitions],
	"NodeDefinitions":          readEvent[NodeDefinitions],
	"MediaAnnounced":           readEvent[MediaAnnounced],
	"MediaReceived":            readEvent[MediaReceived],
	"MediaRejected":            readEvent[MediaRejected],
	"Ready":                    readEvent[Ready],
	"BlockReceived":            readEvent[BlockReceived],
	"NodeChanged":              readEvent[NodeChanged],
	"DigFinishSent":            readEvent[DigFinishSent],
	"ObjectAdded":              readEvent[ObjectAdded],
	"ObjectRemoved":            readEvent[ObjectRemoved],
	"ObjectMoved":              readEvent[ObjectMoved],
	"ObjectChanged":            readEvent[ObjectChanged],
	"PlayerListChanged":        readEvent[PlayerListChanged],
	"ShowFormspec":             readEvent[ShowFormspec],
	"Died":                     readEvent[Died],
	"InventoryFormspecChanged": readEvent[InventoryFormspecChanged],
	"NodeMetadataChanged":      readEvent[NodeMetadataChanged],
	"BlocksForgotten":          readEvent[BlocksForgotten],
	"Moved":                    readEvent[Moved],
	"InventoryChanged":         readEvent[InventoryChanged],
	"HotbarSizeChanged":        readEvent[HotbarSizeChanged],
	"DetachedInventoryChanged": readEvent[DetachedInventoryChanged],
	"HealthChanged":            readEvent[HealthChanged],
	"BreathChanged":            readEvent[BreathChanged],
	"PrivilegesChanged":        readEvent[PrivilegesChanged],
	"Chat":                     readEvent[Chat],
}

// parseEvent reads "Ready", or {"Chat": {...}}.
func parseEvent(raw json.RawMessage) (Event, error) {
	var name string
	var data json.RawMessage
	if json.Unmarshal(raw, &name) != nil {
		var named map[string]json.RawMessage
		if err := json.Unmarshal(raw, &named); err != nil || len(named) != 1 {
			return nil, fmt.Errorf("ferrisluanti: not an event: %s", raw)
		}
		for kind, fields := range named {
			name, data = kind, fields
		}
	}
	if name == "Message" {
		return Message{Raw: data}, nil
	}
	reader, ok := readers[name]
	if !ok {
		return UnknownEvent{Name: name, Data: data}, nil
	}
	event, err := reader(data)
	if err != nil {
		return nil, fmt.Errorf("ferrisluanti: event %s: %w", name, err)
	}
	return event, nil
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
		return nil, err
	}
	select {
	case raw, more := <-c.helper.events:
		if !more {
			if c.isClosed() {
				return nil, ErrClosed
			}
			return nil, c.helper.why
		}
		c.helper.took()
		return parseEvent(raw)
	case <-ctx.Done():
		return nil, ctx.Err()
	}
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
