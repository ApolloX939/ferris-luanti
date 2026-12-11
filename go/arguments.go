package ferrisluanti

// What the methods take, beyond the types the library also gives back.

import (
	"encoding/json"
	"fmt"
)

// ReplyTiming is how long a command's answer is waited for. A nil field is the
// library's default.
type ReplyTiming struct {
	// Quiet ends the answer: this long with no further line (0.5 s).
	Quiet *Seconds `json:"quiet,omitzero"`
	// Limit is the longest the answer is waited for (5 s).
	Limit *Seconds `json:"limit,omitzero"`
}

// WalkInput is what is held down for a step of walking. The zero value stands
// still.
type WalkInput struct {
	// Heading is in degrees: 0 is +z, 90 is -x.
	Heading float32 `json:"heading,omitzero"`
	// Speed is from 0 to 1.
	Speed        float32 `json:"speed,omitzero"`
	Jump         bool    `json:"jump,omitzero"`
	Sneak        bool    `json:"sneak,omitzero"`
	Aux1         bool    `json:"aux1,omitzero"`
	FastMove     bool    `json:"fast_move,omitzero"`
	FreeMove     bool    `json:"free_move,omitzero"`
	Noclip       bool    `json:"noclip,omitzero"`
	Autojump     bool    `json:"autojump,omitzero"`
	Aux1Descends bool    `json:"aux1_descends,omitzero"`
	// AlwaysFlyFast is true if nil.
	AlwaysFlyFast *bool   `json:"always_fly_fast,omitzero"`
	PitchMove     bool    `json:"pitch_move,omitzero"`
	Pitch         float32 `json:"pitch,omitzero"`
}

// PathOptions is how a path may move. A nil field is the library's default:
//
//	ferrisluanti.PathOptions{MaxDrop: new(uint8(1)), Diagonals: new(false)}
type PathOptions struct {
	MaxVisited   *int   `json:"max_visited,omitzero"`
	MaxDrop      *uint8 `json:"max_drop,omitzero"`
	BodyHeight   *uint8 `json:"body_height,omitzero"`
	Diagonals    *bool  `json:"diagonals,omitzero"`
	AvoidLiquid  *bool  `json:"avoid_liquid,omitzero"`
	AvoidHazards *bool  `json:"avoid_hazards,omitzero"`
}

// Region is a box of map blocks in long-term memory, both corners included.
type Region struct {
	Min Pos `json:"min"`
	Max Pos `json:"max"`
	// SeenSince leaves out what was seen before this time, in Unix seconds.
	SeenSince uint64 `json:"seen_since,omitzero"`
}

// InteractAction is one of the protocol's interactions.
type InteractAction string

// The interactions.
const (
	ActionStartDigging     InteractAction = "StartDigging"
	ActionStopDigging      InteractAction = "StopDigging"
	ActionDiggingCompleted InteractAction = "DiggingCompleted"
	ActionPlace            InteractAction = "Place"
	ActionUse              InteractAction = "Use"
	ActionActivate         InteractAction = "Activate"
)

// PointedThing is what an interaction points at.
type PointedThing struct {
	node   *pointedNode
	object *uint16
}

type pointedNode struct {
	Under Pos `json:"under"`
	Above Pos `json:"above"`
}

// PointedNothing points at nothing.
func PointedNothing() PointedThing { return PointedThing{} }

// PointedNode points at the node under, from the side of above.
func PointedNode(under, above Pos) PointedThing {
	return PointedThing{node: &pointedNode{under, above}}
}

// PointedObject points at an object.
func PointedObject(id uint16) PointedThing { return PointedThing{object: &id} }

// MarshalJSON writes it as the library names it.
func (p PointedThing) MarshalJSON() ([]byte, error) {
	switch {
	case p.node != nil:
		return json.Marshal(map[string]any{"Node": p.node})
	case p.object != nil:
		return json.Marshal(map[string]any{"Object": *p.object})
	}
	return json.Marshal("Nothing")
}

// UnmarshalJSON reads it as the library names it.
func (p *PointedThing) UnmarshalJSON(text []byte) error {
	*p = PointedThing{}
	var name string
	if json.Unmarshal(text, &name) == nil {
		if name != "Nothing" {
			return fmt.Errorf("pointed thing %q is not known", name)
		}
		return nil
	}
	var kinds struct {
		Node   *pointedNode
		Object *uint16
	}
	if err := json.Unmarshal(text, &kinds); err != nil {
		return err
	}
	if kinds.Node == nil && kinds.Object == nil {
		return fmt.Errorf("pointed thing %s is not known", text)
	}
	p.node, p.object = kinds.Node, kinds.Object
	return nil
}

// Node gives the node pointed at and the one on the side it is seen from, if
// it is a node.
func (p PointedThing) Node() (under, above Pos, ok bool) {
	if p.node == nil {
		return Pos{}, Pos{}, false
	}
	return p.node.Under, p.node.Above, true
}

// Object gives the id of the object pointed at, if it is one.
func (p PointedThing) Object() (id uint16, ok bool) {
	if p.object == nil {
		return 0, false
	}
	return *p.object, true
}

// Pointed is what a player points at.
type Pointed struct {
	// Thing is the node or object.
	Thing PointedThing `json:"thing"`
	// Boxes are what it is pointed at by, in the world: where an outline
	// around it goes.
	Boxes []Box `json:"boxes"`
}

// InventoryLocation says which inventory.
type InventoryLocation struct {
	kind  string
	value any
}

// CurrentPlayer is the bot's own inventory.
func CurrentPlayer() InventoryLocation { return InventoryLocation{} }

// PlayerInventory is a named player's.
func PlayerInventory(name string) InventoryLocation { return InventoryLocation{"Player", name} }

// NodeInventory is a node's, such as a chest's.
func NodeInventory(pos Pos) InventoryLocation { return InventoryLocation{"NodeMeta", pos} }

// DetachedInventory is one that belongs to no node or player.
func DetachedInventory(name string) InventoryLocation { return InventoryLocation{"Detached", name} }

// MarshalJSON writes it as the library names it.
func (l InventoryLocation) MarshalJSON() ([]byte, error) {
	if l.kind == "" {
		return json.Marshal("CurrentPlayer")
	}
	return json.Marshal(map[string]any{l.kind: l.value})
}

// InventoryAction is a [Move], a [MoveSomewhere], a [Drop] or a [CraftAction].
type InventoryAction interface{ inventoryAction() string }

// Move moves items from one slot to another; a Count of 0 is all of them.
type Move struct {
	Count     uint16            `json:"count"`
	From      InventoryLocation `json:"from"`
	FromList  string            `json:"from_list"`
	FromIndex uint32            `json:"from_index"`
	To        InventoryLocation `json:"to"`
	ToList    string            `json:"to_list"`
	ToIndex   uint32            `json:"to_index"`
}

// MoveSomewhere moves items into any slot of a list that takes them.
type MoveSomewhere struct {
	Count     uint16            `json:"count"`
	From      InventoryLocation `json:"from"`
	FromList  string            `json:"from_list"`
	FromIndex uint32            `json:"from_index"`
	To        InventoryLocation `json:"to"`
	ToList    string            `json:"to_list"`
}

// Drop drops items.
type Drop struct {
	Count     uint16            `json:"count"`
	From      InventoryLocation `json:"from"`
	FromList  string            `json:"from_list"`
	FromIndex uint32            `json:"from_index"`
}

// CraftAction crafts what a crafting grid makes.
type CraftAction struct {
	Count    uint16            `json:"count"`
	CraftInv InventoryLocation `json:"craft_inv"`
}

func (Move) inventoryAction() string          { return "Move" }
func (MoveSomewhere) inventoryAction() string { return "MoveSomewhere" }
func (Drop) inventoryAction() string          { return "Drop" }
func (CraftAction) inventoryAction() string   { return "Craft" }

// FormStep is one thing done to a form, as a player would.
type FormStep interface{ formStep() string }

// SetText types into a field; it sends nothing by itself.
type SetText struct {
	Name string `json:"name"`
	Text string `json:"text"`
}

// SetChecked ticks or clears a checkbox.
type SetChecked struct {
	Name    string `json:"name"`
	Checked bool   `json:"checked"`
}

// SelectItem chooses an entry of a dropdown, from 1.
type SelectItem struct {
	Name  string `json:"name"`
	Index int    `json:"index"`
}

// SelectTab chooses a tab, from 1.
type SelectTab struct {
	Name  string `json:"name"`
	Index int    `json:"index"`
}

// SetScroll moves a scrollbar.
type SetScroll struct {
	Name  string `json:"name"`
	Value int32  `json:"value"`
}

// SetKey gives a key button a new key.
type SetKey struct {
	Name string `json:"name"`
	Key  string `json:"key"`
}

// ClickAction clicks a link in a hypertext.
type ClickAction struct {
	Name   string `json:"name"`
	Action string `json:"action"`
}

// SelectRow selects a row of a table or text list, from 1.
type SelectRow struct {
	Name        string `json:"name"`
	Row         int    `json:"row"`
	DoubleClick bool   `json:"double_click"`
}

// Press presses a button.
type Press struct {
	Button string `json:"button"`
}

// Enter presses Enter in a field.
type Enter struct {
	Field string `json:"field"`
}

// KeyEnter presses Enter with no field in focus.
type KeyEnter struct{}

// KeyUp presses the up arrow.
type KeyUp struct{}

// KeyDown presses the down arrow.
type KeyDown struct{}

// CloseForm dismisses the form, as Escape does.
type CloseForm struct{}

// SubmitForm sends the fields as they are.
type SubmitForm struct{}

func (SetText) formStep() string     { return "SetText" }
func (SetChecked) formStep() string  { return "SetChecked" }
func (SelectItem) formStep() string  { return "SelectItem" }
func (SelectTab) formStep() string   { return "SelectTab" }
func (SetScroll) formStep() string   { return "SetScroll" }
func (SetKey) formStep() string      { return "SetKey" }
func (ClickAction) formStep() string { return "ClickAction" }
func (SelectRow) formStep() string   { return "SelectRow" }
func (Press) formStep() string       { return "Press" }
func (Enter) formStep() string       { return "Enter" }
func (KeyEnter) formStep() string    { return "KeyEnter" }
func (KeyUp) formStep() string       { return "KeyUp" }
func (KeyDown) formStep() string     { return "KeyDown" }
func (CloseForm) formStep() string   { return "Close" }
func (SubmitForm) formStep() string  { return "Submit" }
